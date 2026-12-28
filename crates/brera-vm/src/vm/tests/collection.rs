use super::super::ActiveReceivers;
use super::*;
use std::collections::HashSet;

#[test]
fn map_xml_merge_budgets_staged_updates_atomically() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let span = Span::default();
    let call = |runtime: &mut Vm, id, args: &[Value], name| {
        runtime.eval_map_builtin(id, args, name, span).unwrap()
    };
    call(
        &mut runtime,
        builtin_id::MAP_CREATE,
        &[Value::String("m")],
        "MAP_CREATE",
    )
    .unwrap();
    call(
        &mut runtime,
        builtin_id::MAP_SET,
        &[Value::String("m"), Value::String("a"), Value::String("old")],
        "MAP_SET",
    )
    .unwrap();
    let before = runtime.map_allocation;
    assert_eq!(
        call(
            &mut runtime,
            builtin_id::MAP_CREATE,
            &[Value::String("m")],
            "MAP_CREATE"
        )
        .unwrap(),
        Value::Int(0)
    );
    assert_eq!(runtime.map_allocation, before);
    assert_eq!(
        call(
            &mut runtime,
            builtin_id::MAP_FROMXML,
            &[Value::String("m"), Value::String("<map />")],
            "MAP_FROMXML"
        )
        .unwrap(),
        Value::Int(1)
    );
    assert_eq!(runtime.map_allocation, before);

    let xml =
        "<map><p><k>a</k><v>first</v></p><p><k>b</k><v>new</v></p><p><k>a</k><v>last</v></p></map>";
    assert_eq!(
        call(
            &mut runtime,
            builtin_id::MAP_FROMXML,
            &[Value::String("m"), Value::String(xml)],
            "MAP_FROMXML"
        )
        .unwrap(),
        Value::Int(1)
    );
    let map = &runtime.data.string_maps[&brera_core::EraString::from("m")];
    assert_eq!(
        map.iter()
            .map(|(key, value)| (key.to_string_lossy(), value.to_string_lossy()))
            .collect::<Vec<_>>(),
        [("a".into(), "last".into()), ("b".into(), "new".into())]
    );
    assert_eq!(
        runtime.map_allocation,
        Some((
            2,
            super::persistence::string_maps_snapshot_bytes(&runtime.data.string_maps).unwrap()
        ))
    );

    let before = runtime.data.string_maps.clone();
    let allocation = runtime.map_allocation;
    let error = call(
        &mut runtime,
        builtin_id::MAP_FROMXML,
        &[Value::String("m"), Value::String("<map><broken></map>")],
        "MAP_FROMXML",
    )
    .unwrap_err();
    assert!(matches!(error, VmEvent::Fault { fault } if fault.code == "E_MAP_XML"));
    assert_eq!(runtime.data.string_maps, before);
    assert_eq!(runtime.map_allocation, allocation);
    runtime.map_allocation = Some((
        super::persistence::MAX_SNAPSHOT_MAP_ENTRIES,
        super::persistence::MAX_SNAPSHOT_MAP_BYTES,
    ));
    let error = call(
        &mut runtime,
        builtin_id::MAP_FROMXML,
        &[
            Value::String("m"),
            Value::String("<map><p><k>c</k><v>x</v></p></map>"),
        ],
        "MAP_FROMXML",
    )
    .unwrap_err();
    assert!(matches!(error, VmEvent::Fault { fault } if fault.code == "E_MAP_LIMIT"));
    assert_eq!(runtime.data.string_maps, before);
}

#[test]
fn character_search_ignores_only_the_character_slot() {
    let mut runtime = vm(
        "#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL FINDCHARA(CFLAG:SIDE():0, 0, 0, 1)\nPRINTVL FINDLASTCHARA(CFLAG:SIDE():0, 0, 0, 1)\nPRINTVL FINDCHARA(CFLAG:0:SIDE(), 0, 0, 1)\nPRINTVL N\nRETURN\n@SIDE\n#FUNCTION\nN += 1\nRETURNF 0\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "0", "0", "1"])
        }
    );
}

#[test]
fn character_search_ignored_slot_survives_snapshot() {
    let mut runtime = vm(
        "#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL FINDCHARA(CFLAG:BAD():INNER(), 0, 0, 1)\nPRINTVL N\nRETURN\n@BAD\n#FUNCTION\nN += 100\nRETURNF 0\n@INNER\n#FUNCTION\nN += 1\nRETURNF 0\n",
    );
    let mut output = Vec::new();
    let mut restored = false;
    for _ in 0..1_000 {
        let event = runtime.run(1);
        if matches!(event, VmEvent::Yield) {
            runtime = Vm::restore(runtime.program.clone(), runtime.snapshot())
                .expect("restore search continuation");
            restored = true;
        }
        match event {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(restored && runtime.halted);
    assert_eq!(output, text_lines(&["0", "1"]));
}

#[test]
fn character_scans_skip_unused_indices_but_preserve_operand_effects() {
    let mut runtime = vm(
        "#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL SUMCARRAY(CFLAG:0:IDX(), 0, 0)\nPRINTVL CMATCH(CFLAG:0:IDX(), SIDE(), 0, 0)\nPRINTVL INRANGECARRAY(CFLAG:0:IDX(), 0, 1, 0, 0)\nPRINTVL FINDCHARA(CFLAG:0:IDX(), SIDE(), 0, 0)\nPRINTVL N\nRETURN\n@IDX\n#FUNCTION\nRETURNF 999999\n@SIDE\n#FUNCTION\nN += 1\nRETURNF 0\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["0", "0", "0", "-1", "2"])
        }
    );
    let mut runtime = vm(
        "#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL CMATCH(CFLAG:0:IDX(), SIDE(), 0, 1)\nRETURN\n@IDX\n#FUNCTION\nRETURNF 999999\n@SIDE\n#FUNCTION\nN += 1\nRETURNF 0\n",
    );
    assert!(
        matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE")
    );
    assert_eq!(runtime.integer_variable("N"), 1);
    for expression in [
        "SUMCARRAY(CFLAG:0:IDX(), 0, 1)",
        "INRANGECARRAY(CFLAG:0:IDX(), 0, 1, 0, 1)",
        "FINDCHARA(CFLAG:0:IDX(), 0, 0, 1)",
        "MAXCARRAY(CFLAG:0:IDX(), 0, 0)",
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL {expression}\nRETURN\n@IDX\n#FUNCTION\nRETURNF 999999\n"
        );
        let mut runtime = vm(&source);
        assert!(
            matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE"),
            "{expression}"
        );
    }
}

#[test]
fn array_find_rechecks_character_after_needle() {
    for function in ["FINDELEMENT", "FINDLASTELEMENT"] {
        let source = format!(
            "@SYSTEM_TITLE\nADDVOIDCHARA\nCFLAG:0:0 = 5\nPRINTVL {function}(CFLAG:0:0, NEEDLE(), 0, 1)\nRETURN\n@NEEDLE\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        assert!(
            matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE"),
            "{function}"
        );
    }
    let mut runtime = vm(
        "@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL FINDELEMENT(CFLAG:0:0, NEEDLE(), 0, 0)\nRETURN\n@NEEDLE\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1"])
        }
    );
}

#[test]
fn map_removals_keep_allocation_accounting_current() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let span = Span::default();
    for (id, args, name) in [
        (
            builtin_id::MAP_CREATE,
            vec![Value::String("m")],
            "MAP_CREATE",
        ),
        (
            builtin_id::MAP_SET,
            vec![
                Value::String("m"),
                Value::String("key"),
                Value::String("value"),
            ],
            "MAP_SET",
        ),
    ] {
        runtime
            .eval_map_builtin(id, &args, name, span)
            .unwrap()
            .unwrap();
    }
    let before = runtime.map_allocation.expect("allocation cached");
    runtime
        .eval_map_builtin(
            builtin_id::MAP_REMOVE,
            &[Value::String("m"), Value::String("missing")],
            "MAP_REMOVE",
            span,
        )
        .unwrap()
        .unwrap();
    assert_eq!(runtime.map_allocation, Some(before));
    runtime
        .eval_map_builtin(
            builtin_id::MAP_REMOVE,
            &[Value::String("m"), Value::String("key")],
            "MAP_REMOVE",
            span,
        )
        .unwrap()
        .unwrap();
    assert_eq!(runtime.map_allocation, Some((before.0 - 1, before.1 - 16)));
    assert_eq!(
        runtime.map_allocation.unwrap().1,
        super::persistence::string_maps_snapshot_bytes(&runtime.data.string_maps).unwrap()
    );
}

#[test]
fn clearing_a_map_preserves_other_maps_and_recovers_invalid_accounting() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let call = |runtime: &mut Vm, id, args: &[Value], name| {
        runtime
            .eval_map_builtin(id, args, name, Span::default())
            .unwrap()
            .unwrap()
    };
    let mut retired = StringMap::new();
    retired.insert("old".into(), "value".into());
    runtime.data.retired_string_maps.insert(1, retired);
    runtime.map_allocation = None;
    let clear = [Value::String("clear")];
    let other = [Value::String("other")];
    for args in [&clear, &other] {
        call(&mut runtime, builtin_id::MAP_CREATE, args, "MAP_CREATE");
    }
    let set = |runtime: &mut Vm, name: Value| {
        let args = [name, Value::String("key😀"), Value::String("value😀")];
        call(runtime, builtin_id::MAP_SET, &args, "MAP_SET");
    };
    set(&mut runtime, other[0].clone());
    let before = runtime.map_allocation.expect("allocation cached");
    set(&mut runtime, clear[0].clone());
    call(&mut runtime, builtin_id::MAP_CLEAR, &clear, "MAP_CLEAR");
    assert_eq!(runtime.map_allocation, Some(before));
    assert_eq!(runtime.data.retired_string_maps[&1].len(), 1);

    set(&mut runtime, clear[0].clone());
    runtime.map_allocation = Some((0, 0));
    call(&mut runtime, builtin_id::MAP_CLEAR, &clear, "MAP_CLEAR");
    assert_eq!(runtime.map_allocation, None);
    set(&mut runtime, other[0].clone());
    assert_eq!(runtime.map_allocation, Some(before));
}

#[test]
fn map_creation_stops_at_snapshot_collection_limit() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    for index in 0..super::persistence::MAX_SNAPSHOT_STRING_MAPS {
        let result = runtime
            .eval_map_builtin(
                builtin_id::MAP_CREATE,
                &[Value::String(format!("map-{index}"))],
                "MAP_CREATE",
                Span::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(result, Value::Int(1));
    }
    let result = runtime
        .eval_map_builtin(
            builtin_id::MAP_CREATE,
            &[Value::String("overflow")],
            "MAP_CREATE",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert_eq!(
        runtime.data.string_maps.len(),
        super::persistence::MAX_SNAPSHOT_STRING_MAPS
    );
    assert!(runtime.snapshot().string_maps.len() <= super::persistence::MAX_SNAPSHOT_STRING_MAPS);
}

#[test]
fn map_creation_rejects_names_over_the_snapshot_budget() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let existing_name = "e".repeat(super::persistence::MAX_SNAPSHOT_MAP_BYTES / 2);
    runtime
        .data
        .string_maps
        .insert(existing_name.into(), StringMap::new());
    let result = runtime
        .eval_map_builtin(
            builtin_id::MAP_CREATE,
            &[Value::String("new-map")],
            "MAP_CREATE",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert_eq!(runtime.data.string_maps.len(), 1);
}

#[test]
fn data_table_mutation_respects_the_aggregate_snapshot_budget() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let large = "x".repeat(super::persistence::MAX_SNAPSHOT_TABLE_BYTES / 2);
    let mut existing = DataTable::new();
    assert!(existing.add_column(large, crate::data_table::DataKind::String, true));
    runtime.data.data_tables.insert("existing".into(), existing);

    let mut target = DataTable::new();
    assert!(target.add_column("value".into(), crate::data_table::DataKind::String, true));
    assert_eq!(target.column_index("value"), Some(1));
    assert_eq!(target.add_row(&[]).expect("target row"), 1);
    runtime.data.data_tables.insert("target".into(), target);

    let value = "y".repeat(super::persistence::MAX_SNAPSHOT_TABLE_BYTES / 2);
    let result = runtime
        .eval_data_table_builtin(
            builtin_id::DT_CELL_SET,
            &[
                Value::String("target"),
                Value::Int(1),
                Value::String("value"),
                Value::String(value),
                Value::Int(1),
            ],
            "DT_CELL_SET",
            Span::default(),
        )
        .unwrap()
        .unwrap_err();
    let VmEvent::Fault { fault } = result else {
        panic!("expected DataTable budget fault");
    };
    assert_eq!(fault.code, "E_DT_BUDGET");
    assert!(runtime.snapshot().data_tables.len() <= super::persistence::MAX_SNAPSHOT_TABLES);
}

#[test]
fn unreferenced_releases_do_not_block_immediate_recreation() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let span = Span::default();

    assert_eq!(
        runtime
            .eval_map_builtin(
                builtin_id::MAP_CREATE,
                &[Value::String("m")],
                "MAP_CREATE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert_eq!(
        runtime
            .eval_map_builtin(
                builtin_id::MAP_RELEASE,
                &[Value::String("m")],
                "MAP_RELEASE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert!(runtime.data.retired_string_maps.is_empty());
    assert_eq!(
        runtime
            .eval_map_builtin(
                builtin_id::MAP_CREATE,
                &[Value::String("m")],
                "MAP_CREATE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );

    assert_eq!(
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_CREATE,
                &[Value::String("t")],
                "DT_CREATE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert_eq!(
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_RELEASE,
                &[Value::String("t")],
                "DT_RELEASE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert!(runtime.data.retired_data_tables.is_empty());
    assert_eq!(
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_CREATE,
                &[Value::String("t")],
                "DT_CREATE",
                span,
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
}

#[test]
fn data_table_from_xml_respects_the_aggregate_snapshot_budget() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let large = "x".repeat(super::persistence::MAX_SNAPSHOT_TABLE_BYTES - 4096);
    let mut existing = DataTable::new();
    assert!(existing.add_column(large, crate::data_table::DataKind::String, true));
    assert!(
        existing.allocation_bytes().unwrap() + 16 <= super::persistence::MAX_SNAPSHOT_TABLE_BYTES
    );
    runtime.data.data_tables.insert("existing".into(), existing);

    let mut imported = DataTable::new();
    assert!(imported.add_column("y".repeat(8192), crate::data_table::DataKind::String, true));
    let (schema, data) = crate::data_table_xml::to_xml("import", &imported).unwrap();
    let result = runtime
        .eval_data_table_builtin(
            builtin_id::DT_FROMXML,
            &[
                Value::String("import"),
                Value::String(schema),
                Value::String(data),
            ],
            "DT_FROMXML",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert_eq!(runtime.data.data_tables.len(), 1);
    assert!(
        runtime
            .data
            .data_tables
            .contains_key(&brera_core::EraString::from("existing"))
    );
}

#[test]
fn xml_creation_stops_at_snapshot_collection_limit() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    for index in 0..super::persistence::MAX_SNAPSHOT_XML_DOCUMENTS {
        let result = runtime
            .eval_xml_builtin(
                builtin_id::XML_DOCUMENT,
                &[
                    Value::String(format!("xml-{index}")),
                    Value::String("<root />"),
                ],
                "XML_DOCUMENT",
                Span::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(result, Value::Int(1));
    }
    let result = runtime
        .eval_xml_builtin(
            builtin_id::XML_DOCUMENT,
            &[Value::String("overflow"), Value::String("<root />")],
            "XML_DOCUMENT",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert_eq!(
        runtime.data.xml_documents.len(),
        super::persistence::MAX_SNAPSHOT_XML_DOCUMENTS
    );
    assert!(
        runtime.snapshot().xml_documents.len() <= super::persistence::MAX_SNAPSHOT_XML_DOCUMENTS
    );
}

#[test]
fn xml_snapshot_bytes_charge_document_names_once() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let name = brera_core::EraString::from("document");
    let replacement = "<root><replacement /></root>";
    let new_name = brera_core::EraString::from("new-document");
    let new_xml = "<root />";
    runtime
        .data
        .xml_documents
        .insert(name.clone(), "<root />".into());

    let before = super::persistence::xml_documents_snapshot_bytes(&runtime.data.xml_documents)
        .expect("document fits");
    assert_eq!(
        before,
        name.utf16_len() * 2 + "<root />".len(),
        "the document name is part of the snapshot budget"
    );

    let after_replacement = super::persistence::xml_snapshot_bytes_after_replace(
        &runtime.data.xml_documents,
        &name,
        replacement,
    )
    .expect("replacement fits");
    assert_eq!(
        after_replacement,
        before - "<root />".len() + replacement.len(),
        "replacing a document charges its name only once"
    );

    let after_new = super::persistence::xml_snapshot_bytes_after_replace(
        &runtime.data.xml_documents,
        &new_name,
        new_xml,
    )
    .expect("new document fits");
    assert_eq!(
        after_new,
        before + new_name.utf16_len() * 2 + new_xml.len(),
        "a new document charges both its name and body"
    );
}

#[test]
fn map_snapshot_bytes_charge_replaced_keys_once() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let name = brera_core::EraString::from("map");
    let key = brera_core::EraString::from("key");
    let old = brera_core::EraString::from("old");
    let replacement = brera_core::EraString::from("replacement");
    runtime
        .data
        .string_maps
        .insert(name.clone(), StringMap::new());
    runtime.data.string_maps[&name].insert(key.clone(), old.clone());
    let before = super::persistence::string_maps_snapshot_bytes(&runtime.data.string_maps).unwrap();
    for (key, value) in [
        (key, replacement.clone()),
        ("new-key".into(), "new-value".into()),
    ] {
        assert_eq!(
            runtime
                .eval_map_builtin(
                    builtin_id::MAP_SET,
                    &[
                        Value::Text(name.clone()),
                        Value::Text(key),
                        Value::Text(value)
                    ],
                    "MAP_SET",
                    Span::default()
                )
                .unwrap()
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            runtime.map_allocation,
            Some((
                runtime.data.string_maps[&name].len(),
                super::persistence::string_maps_snapshot_bytes(&runtime.data.string_maps).unwrap()
            ))
        );
    }
    assert_eq!(
        runtime.map_allocation.unwrap().1,
        before - old.utf16_len() * 2
            + replacement.utf16_len() * 2
            + "new-key".len() * 2
            + "new-value".len() * 2
    );
    runtime
        .eval_map_builtin(
            builtin_id::MAP_CLEAR,
            &[Value::Text(name.clone())],
            "MAP_CLEAR",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(runtime.map_allocation, Some((0, "map".len() * 2)));
    runtime
        .eval_map_builtin(
            builtin_id::MAP_SET,
            &[
                Value::Text(name),
                Value::String("key"),
                Value::String("value"),
            ],
            "MAP_SET",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        runtime.map_allocation,
        Some((1, ("map".len() + "key".len() + "value".len()) * 2))
    );
}

#[test]
fn map_builtins_preserve_unpaired_utf16_names_keys_and_values() {
    let mut runtime = vm("@SYSTEM_TITLE\n\
         RESULT = MAP_CREATE(UNICODE(0xD800))\n\
         RESULT = MAP_SET(UNICODE(0xD800), UNICODE(0xD801), UNICODE(0xD802))\n\
         RESULT = MAP_SET(UNICODE(0xD800), \"�\", \"replacement\")\n\
         RESULT = MAP_CREATE(\"�\")\n\
         RETURN\n");
    assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));

    let name = brera_core::EraString::from_utf16([0xd800]);
    let key = brera_core::EraString::from_utf16([0xd801]);
    let value = brera_core::EraString::from_utf16([0xd802]);
    assert_eq!(runtime.data.string_maps.len(), 2);
    assert_eq!(runtime.data.string_maps[&name].len(), 2);
    assert_eq!(runtime.data.string_maps[&name][&key], value);
    assert_eq!(
        runtime.data.string_maps[&name][&brera_core::EraString::from("�")],
        brera_core::EraString::from("replacement")
    );
}

#[test]
fn map_set_captures_target_before_key_evaluation() {
    let mut runtime = vm("@SYSTEM_TITLE\n\
         PRINTVL MAP_SET(\"missing\", CREATE_MAP(), \"value\")\n\
         PRINTVL MAP_EXIST(\"missing\")\n\
         RESULT = MAP_CREATE(\"replace\")\n\
         PRINTVL MAP_SET(\"replace\", REPLACE_MAP(), \"value\")\n\
         PRINTVL MAP_SIZE(\"replace\")\n\
         RESULT = MAP_CREATE(\"nested\")\n\
         PRINTVL MAP_SET(\"nested\", SET_NESTED(), \"outer\")\n\
         PRINTSL MAP_GET(\"nested\", \"inner\")\n\
         PRINTSL MAP_GET(\"nested\", \"outer\")\n\
         RETURN\n\
         @CREATE_MAP()\n\
         #FUNCTIONS\n\
         RESULT = MAP_CREATE(\"missing\")\n\
         RETURNF \"created\"\n\
         @REPLACE_MAP()\n\
         #FUNCTIONS\n\
         RESULT = MAP_RELEASE(\"replace\")\n\
         RESULT = MAP_CREATE(\"replace\")\n\
         RETURNF \"replaced\"\n\
         @SET_NESTED()\n\
         #FUNCTIONS\n\
         RESULT = MAP_SET(\"nested\", \"inner\", \"nested\")\n\
         RETURNF \"outer\"\n");
    let mut output = Vec::new();
    for _ in 0..100 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected map test to halt, got {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "-1\n0\n1\n0\n1\nnested\nouter");
}

#[test]
fn map_set_target_identity_survives_host_snapshot_restore() {
    let source = "@SYSTEM_TITLE\n\
                  RESULT = MAP_CREATE(\"m\")\n\
                  PRINTVL MAP_SET(\"m\", GETLINESTR(\"-=\"), \"value\")\n\
                  PRINTSL MAP_GET(\"m\", \"1\")\n\
                  RETURN\n";
    let mut original = vm(source);
    let event = loop {
        match original.run(100) {
            event @ VmEvent::HostRequest { .. } => break event,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected MAP_SET key evaluation to suspend, got {event:?}"),
        }
    };
    let VmEvent::HostRequest { id, .. } = event else {
        panic!("expected MAP_SET key evaluation to suspend on a host request");
    };

    let mut restored = vm(source);
    restored.apply_snapshot(original.snapshot()).unwrap();
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(id, HostResponse::Text { value: "1".into() })
        .unwrap();

    let mut output = Vec::new();
    for _ in 0..100 {
        match restored.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected MAP_SET snapshot test to halt, got {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "1\nvalue");
}

#[test]
fn map_lookup_receiver_identity_and_missing_guard() {
    let mut runtime = vm("@SYSTEM_TITLE\n\
         PRINTSL MAP_GET(\"missing\", CREATE_MISSING())\n\
         PRINTVL MAP_EXIST(\"missing\")\n\
         RESULT = MAP_CREATE(\"get\")\n\
         RESULT = MAP_SET(\"get\", \"old\", \"value\")\n\
         PRINTSL MAP_GET(\"get\", REPLACE_GET())\n\
         PRINTSL MAP_GET(\"get\", \"old\")\n\
         RESULT = MAP_CREATE(\"has\")\n\
         RESULT = MAP_SET(\"has\", \"old\", \"value\")\n\
         PRINTVL MAP_HAS(\"has\", REPLACE_HAS())\n\
         RESULT = MAP_CREATE(\"remove\")\n\
         RESULT = MAP_SET(\"remove\", \"old\", \"value\")\n\
         PRINTVL MAP_REMOVE(\"remove\", REPLACE_REMOVE())\n\
         PRINTSL MAP_GET(\"remove\", \"old\")\n\
         RETURN\n\
         @CREATE_MISSING()\n\
         #FUNCTIONS\n\
         RESULT = MAP_CREATE(\"missing\")\n\
         RETURNF \"old\"\n\
         @REPLACE_GET()\n\
         #FUNCTIONS\n\
         RESULT = MAP_RELEASE(\"get\")\n\
         RESULT = MAP_CREATE(\"get\")\n\
         RESULT = MAP_SET(\"get\", \"old\", \"new\")\n\
         RETURNF \"old\"\n\
         @REPLACE_HAS()\n\
         #FUNCTIONS\n\
         RESULT = MAP_RELEASE(\"has\")\n\
         RESULT = MAP_CREATE(\"has\")\n\
         RETURNF \"old\"\n\
         @REPLACE_REMOVE()\n\
         #FUNCTIONS\n\
         RESULT = MAP_RELEASE(\"remove\")\n\
         RESULT = MAP_CREATE(\"remove\")\n\
         RESULT = MAP_SET(\"remove\", \"old\", \"new\")\n\
         RETURNF \"old\"\n");
    let mut output = Vec::new();
    for _ in 0..100 {
        match runtime.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("expected map receiver test to halt, got {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "\n0\nvalue\nnew\n1\n1\nnew");
}

#[test]
fn map_set_mutates_the_captured_retired_map() {
    let mut runtime = vm(r##"
@SYSTEM_TITLE
RESULT = MAP_CREATE("captured")
RESULT = MAP_SET("captured", "old", "value")
PRINTSL MAP_GET("captured", INNER_SET())
RETURN
@INNER_SET()
#FUNCTIONS
RESULT = MAP_SET("captured", REPLACE_CAPTURED(), "value")
RETURNF "new"
@REPLACE_CAPTURED()
#FUNCTIONS
RESULT = MAP_RELEASE("captured")
RESULT = MAP_CREATE("captured")
RETURNF "new"
"##);
    let VmEvent::OutputBatch { ops } = runtime.run(100) else {
        panic!("expected detached MAP_SET output");
    };
    assert_eq!(output_text(&ops), "value");
}

#[test]
fn scalar_data_table_row_set_mutates_the_captured_retired_table() {
    let mut runtime = vm(r##"
@SYSTEM_TITLE
PRINTSL DT_CELL_GETS("db", SET_RETIRED_ROW(), "value", 1)
RETURN
@SET_RETIRED_ROW()
#FUNCTION
RESULT = DT_ROW_SET("db", 1, "value", REPLACE_TABLE())
RETURNF 1
@REPLACE_TABLE()
#FUNCTIONS
RESULT = DT_RELEASE("db")
RESULT = DT_CREATE("db")
RESULT = DT_COLUMN_ADD("db", "value")
RETURNF "replacement"
"##);
    let mut table = DataTable::new();
    assert!(table.add_column("value".into(), crate::data_table::DataKind::String, true));
    table.add_row(&[]).expect("row");
    runtime.data.data_tables.insert("db".into(), table);
    let VmEvent::OutputBatch { ops } = runtime.run(100) else {
        panic!("expected scalar DT_ROW_SET output");
    };
    assert_eq!(output_text(&ops), "replacement");
    assert!(
        runtime.data.data_tables[&brera_core::EraString::from("db")]
            .rows
            .is_empty()
    );
    assert!(runtime.data.retired_data_tables.is_empty());
}

#[test]
fn data_table_row_remove_narrows_count_before_guard() {
    let mut runtime = vm("#DIM IDS, 1\n@SYSTEM_TITLE\nRETURN\n");
    let mut table = DataTable::new();
    table.add_row(&[]).expect("row");
    runtime.data.data_tables.insert("db".into(), table);
    let ids = runtime.variable_ids["IDS"];
    runtime.set_internal(ids, vec![0], Value::Int(1));

    for count in [2_147_483_648_i64, 4_294_967_296_i64] {
        assert_eq!(
            runtime
                .finish_data_table_row_remove_with_generation(
                    &"db".into(),
                    ids,
                    count,
                    None,
                    Span::default(),
                )
                .expect("wide count"),
            0
        );
        assert_eq!(
            runtime.data.data_tables[&brera_core::EraString::from("db")]
                .rows
                .len(),
            1
        );
    }
}

#[test]
fn data_table_cache_keeps_distinct_generations_separate() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let name = brera_core::EraString::from("table");
    let mut first = DataTable::new();
    assert!(first.add_column("old".into(), DataKind::Int64, true));
    first.add_row(&[("old".into(), DataValue::Int(1))]).unwrap();
    runtime.replace_data_table(name.clone(), first);
    let old = runtime.capture_data_table_generation(&name).unwrap();
    runtime.active_receivers.push(Some(ActiveReceivers {
        tables: HashSet::from([old]),
        ..Default::default()
    }));

    let mut second = DataTable::new();
    assert!(second.add_column("new".into(), DataKind::Int64, true));
    second
        .add_row(&[("new".into(), DataValue::Int(2))])
        .unwrap();
    runtime.replace_data_table(name.clone(), second);
    let current = runtime.capture_data_table_generation(&name).unwrap();
    assert_ne!(old, current);
    for (generation, filter) in [(old, "old = 1"), (current, "new = 2")] {
        assert_eq!(
            runtime
                .finish_data_table_select_with_generation(
                    &name,
                    Some(filter),
                    None,
                    None,
                    Some(generation),
                    Span::default(),
                )
                .unwrap(),
            1
        );
    }
    let has_generation = |runtime: &Vm, generation| {
        runtime
            .data_table_index_cache
            .iter()
            .chain(&runtime.data_table_index_cache_lru)
            .any(|(cached, id, index)| {
                cached == &name && *id == Some(generation) && index.estimated_bytes().0 > 0
            })
    };
    assert!(has_generation(&runtime, old) && has_generation(&runtime, current));

    assert_eq!(
        runtime
            .eval_data_table_builtin_with_generation(
                builtin_id::DT_COLUMN_ADD,
                &[
                    Value::String("table"),
                    Value::String("extra"),
                    Value::String("int64"),
                ],
                "DT_COLUMN_ADD",
                Span::default(),
                Some(old),
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert!(!has_generation(&runtime, old));
    assert!(has_generation(&runtime, current));
    assert!(
        runtime
            .data_table_query_cache
            .keys()
            .any(|(cached, _, _)| cached == &name)
    );
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &name,
                Some("old = 1"),
                None,
                None,
                Some(old),
                Span::default(),
            )
            .unwrap(),
        1
    );

    runtime
        .data_table_for_generation_mut(&name, Some(current))
        .unwrap()
        .add_column("later".into(), DataKind::Int64, true);
    assert!(has_generation(&runtime, old));
    assert!(!has_generation(&runtime, current));
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &name,
                Some("old = 1"),
                None,
                None,
                Some(old),
                Span::default(),
            )
            .unwrap(),
        1
    );

    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &name,
                Some("new = 2"),
                None,
                None,
                Some(current),
                Span::default(),
            )
            .unwrap(),
        1
    );
    let old_bytes = runtime
        .data_table_for_generation(&name, Some(old))
        .unwrap()
        .allocation_bytes()
        .unwrap();
    let current_bytes = runtime
        .data_table_for_generation(&name, Some(current))
        .unwrap()
        .allocation_bytes()
        .unwrap();
    runtime.data_table_append_allocation = Some((name.clone(), Some(old), old_bytes));
    runtime.data_table_append_allocation_lru = vec![(name.clone(), Some(current), current_bytes)];
    runtime.data_table_allocation_limit(&name, Some(current));
    runtime.prune_retired_receivers();
    assert!(runtime.data.retired_data_tables.contains_key(&old));
    assert!(has_generation(&runtime, old) && has_generation(&runtime, current));

    runtime.active_receivers.clear();
    runtime.prune_retired_receivers();
    assert!(!runtime.data.retired_data_tables.contains_key(&old));
    assert!(!has_generation(&runtime, old) && has_generation(&runtime, current));
    assert!(runtime.data_table_append_allocation.is_none());
    assert_eq!(
        runtime.data_table_append_allocation_lru,
        vec![(name.clone(), Some(current), current_bytes)]
    );
    assert!(runtime.data_table_sibling_cache.is_none());
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &name,
                Some("new = 2"),
                None,
                None,
                Some(current),
                Span::default(),
            )
            .unwrap(),
        1
    );
}

#[test]
fn data_table_lifecycle_preserves_other_tables_caches() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let a = brera_core::EraString::from("a");
    let b = brera_core::EraString::from("b");
    for name in [&a, &b] {
        let mut table = DataTable::new();
        assert!(table.add_column("value".into(), DataKind::Int64, true));
        table
            .add_row(&[("value".into(), DataValue::Int(1))])
            .unwrap();
        runtime.replace_data_table(name.clone(), table);
    }
    for name in [&a, &b] {
        assert_eq!(
            runtime
                .finish_data_table_select_with_generation(
                    name,
                    Some("value = 1"),
                    None,
                    None,
                    None,
                    Span::default(),
                )
                .unwrap(),
            1
        );
    }
    let has_index = |runtime: &Vm, name: &brera_core::EraString| {
        runtime
            .data_table_index_cache
            .iter()
            .chain(&runtime.data_table_index_cache_lru)
            .any(|(cached, _, index)| cached == name && index.estimated_bytes().0 > 0)
    };
    let has_plan = |runtime: &Vm, name: &brera_core::EraString| {
        runtime
            .data_table_query_cache
            .keys()
            .any(|(cached, _, _)| cached == name)
    };
    assert!(has_index(&runtime, &a) && has_index(&runtime, &b));
    assert!(has_plan(&runtime, &a) && has_plan(&runtime, &b));

    for id in [builtin_id::DT_CREATE, builtin_id::DT_RELEASE] {
        assert_eq!(
            runtime
                .eval_data_table_builtin(
                    id,
                    &[Value::String("scratch")],
                    "DataTable lifecycle",
                    Span::default(),
                )
                .unwrap()
                .unwrap(),
            Value::Int(1)
        );
        assert!(has_index(&runtime, &a) && has_index(&runtime, &b));
        assert!(has_plan(&runtime, &a) && has_plan(&runtime, &b));
        assert!(runtime.data_table_sibling_cache.is_none());
    }

    assert_eq!(
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_COLUMN_REMOVE,
                &[Value::String("b"), Value::String("value")],
                "DT_COLUMN_REMOVE",
                Span::default(),
            )
            .unwrap()
            .unwrap(),
        Value::Int(1)
    );
    assert!(has_index(&runtime, &a) && !has_index(&runtime, &b));
    assert!(has_plan(&runtime, &a) && !has_plan(&runtime, &b));

    runtime.replace_data_table(a.clone(), DataTable::new());
    assert!(!has_index(&runtime, &a) && !has_plan(&runtime, &a));
    let Err(VmEvent::Fault { fault }) = runtime.finish_data_table_select_with_generation(
        &a,
        Some("value = 1"),
        None,
        None,
        None,
        Span::default(),
    ) else {
        panic!("replacement must compile its own query");
    };
    assert_eq!(fault.code, "E_DT_FILTER");
}

#[test]
fn data_table_query_cache_keeps_raw_table_names_separate() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let raw_name = brera_core::EraString::from_utf16([0xd800]);
    let replacement_name = brera_core::EraString::from("�");

    let mut first = DataTable::new();
    assert!(first.add_column("left".into(), crate::data_table::DataKind::Int64, true));
    first
        .add_row(&[("left".into(), crate::data_table::DataValue::Int(1))])
        .unwrap();
    let mut second = DataTable::new();
    assert!(second.add_column("right".into(), crate::data_table::DataKind::Int64, true));
    second
        .add_row(&[("right".into(), crate::data_table::DataValue::Int(1))])
        .unwrap();
    runtime.data.data_tables.insert(raw_name.clone(), first);
    runtime
        .data
        .data_tables
        .insert(replacement_name.clone(), second);

    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &raw_name,
                Some("left >= 1"),
                None,
                None,
                None,
                Span::default(),
            )
            .unwrap(),
        1
    );
    let Err(VmEvent::Fault { fault }) = runtime.finish_data_table_select_with_generation(
        &replacement_name,
        Some("left >= 1"),
        None,
        None,
        None,
        Span::default(),
    ) else {
        panic!("expected the second table to compile its own query plan");
    };
    assert_eq!(fault.code, "E_DT_FILTER");

    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert_eq!(restored.data.data_tables.len(), 2);
    assert_eq!(
        restored.data.data_tables.get(&raw_name).unwrap().columns[1].name,
        brera_core::EraString::from("left")
    );
}

#[test]
fn data_table_from_xml_rejects_lossy_utf16_inputs_without_mutation() {
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let (schema, data) = crate::data_table_xml::to_xml("db", &DataTable::new()).unwrap();
    let raw_name = brera_core::EraString::from_utf16([0xd800]);
    let result = runtime
        .eval_data_table_builtin(
            builtin_id::DT_FROMXML,
            &[
                Value::String(raw_name.clone()),
                Value::String(schema.clone()),
                Value::String(data.clone()),
            ],
            "DT_FROMXML",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert!(runtime.data.data_tables.is_empty());

    let result = runtime
        .eval_data_table_builtin(
            builtin_id::DT_FROMXML,
            &[
                Value::String("db"),
                Value::String(brera_core::EraString::from_utf16([0xd801])),
                Value::String(data),
            ],
            "DT_FROMXML",
            Span::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(result, Value::Int(0));
    assert!(runtime.data.data_tables.is_empty());
}

#[test]
fn string_assignment_preserves_map_columns_and_unicode_whitespace() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\n#DIMS MAP\nMAP = \t\u{3000}\u{200b}\u{3000}\u{200b}■\u{3000} \t\nPRINTSL MAP\nMAP '= REPLACE(MAP, UNICODE(0x200B), \"\")\nPRINTSL MAP\nMAP = \t padded \t\nPRINTSL MAP\nMAP = \u{a0}edge\u{a0}\nPRINTS MAP\nRETURN\n",
    );
    let mut output = Vec::new();
    loop {
        match runtime.run(10_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected map assignment event: {event:?}"),
        }
    }
    assert_eq!(
        output_text(&output),
        "\u{3000}\u{200b}\u{3000}\u{200b}■\u{3000}\n\u{3000}\u{3000}■\u{3000}\npadded\n\u{a0}edge\u{a0}",
    );
}

#[test]
fn nested_calls_share_repeat_count() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nREPEAT 3\nCALL INNER\nPRINTVL COUNT\nREND\nRETURN\n\
         @INNER\nREPEAT 2\nPRINTV COUNT\nREND\nPRINTL\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected nested repeat output");
    };
    assert_eq!(output_text(&ops), "0\n1\n\n2");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn repeat_count_is_visible_in_called_helpers() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nREPEAT 3\nCALL SHOW\nCALLFORM SHOW\nPRINTVL READ_COUNT()\nREND\nRETURN\n\
         @SHOW\nPRINTVL COUNT\nRETURN\n\
         @READ_COUNT()\n#FUNCTION\nRETURNF COUNT\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(10_000) else {
        panic!("expected helper output");
    };
    assert_eq!(output_text(&ops), "0\n0\n0\n1\n1\n1\n2\n2\n2");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn repeat_count_is_not_reset_on_entry_or_tail_calls() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCOUNT = 7\nCALL DORMANT\nPRINTVL COUNT\nRETURN\n\
         @DORMANT\nPRINTVL COUNT\nIF 0\nREPEAT 2\nREND\nENDIF\nJUMP CHANGE\n\
         @CHANGE\nPRINTVL COUNT\nCOUNT = 9\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected shared counter output");
    };
    assert_eq!(output_text(&ops), "7\n7\n9");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn repeat_count_writes_survive_calls_and_snapshot_restore() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nREPEAT 5\nCALL CHANGE\nPRINTVL COUNT\nREND\nRETURN\n\
         @CHANGE\nINPUT\nCOUNT = 4\nRETURN\n",
    );
    let generation = run_to_input(&mut vm);
    let mut vm = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected restored helper output");
    };
    assert_eq!(output_text(&ops), "4");
    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
}

#[test]
fn initializes_sparse_dynamic_string_arrays_on_function_entry() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL SHOW\nRETURN\n\
         @SHOW\n#DIMS DYNAMIC OPTIONS = \"continue\", \"newGame\", \"settings\"\n\
         PRINTFORML %OPTIONS:0%/%OPTIONS:1%/%OPTIONS:2%\nRETURN\n");
    let function = vm
        .program
        .functions
        .iter()
        .find(|function| function.name == "SHOW")
        .expect("SHOW");
    let options = function.local_variables[function
        .local_names
        .iter()
        .position(|name| name == "OPTIONS")
        .expect("OPTIONS")];
    vm.data.dense_variables[options as usize] = None;

    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected sparse local initializer output");
    };
    assert_eq!(output_text(&ops), "continue/newGame/settings");
}

#[test]
fn restores_sparse_dynamic_arrays_after_nested_calls() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL OUTER\nRETURN\n\
         @OUTER\n#DIMS DYNAMIC VALUES = \"outer\", \"saved\"\n\
         CALL INNER\nPRINTFORML %VALUES:0%/%VALUES:1%\nRETURN\n\
         @INNER\n#DIMS DYNAMIC VALUES = \"inner\", \"temporary\"\nRETURN\n");
    for name in ["OUTER", "INNER"] {
        let function = vm
            .program
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("function");
        let variable = function.local_variables[function
            .local_names
            .iter()
            .position(|local| local == "VALUES")
            .expect("VALUES")];
        vm.data.dense_variables[variable as usize] = None;
    }

    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected restored sparse local output");
    };
    assert_eq!(output_text(&ops), "outer/saved");
}

#[test]
fn repeated_host_builtin_results_survive_expression_suspension() {
    let mut vm = vm(
        "@SYSTEM_TITLE\n#DIM DYNAMIC X, 2\nX:0 = (SPRITEWIDTH(\"A\") * (((CLIENTWIDTH() / 2) * 100 / SPRITEWIDTH(\"A\")))) / 100\nX:1 = (SPRITEHEIGHT(\"A\") * (((CLIENTWIDTH() / 2) * 100 / SPRITEWIDTH(\"A\")))) / 100\nPRINTVL X:0\nPRINTVL X:1\nRETURN\n",
    );
    // Division evaluates each denominator before its left operand.
    for expected in ["width", "width", "client", "height", "width", "client"] {
        let VmEvent::HostRequest { id, request } = vm.run(100) else {
            panic!("expected host request");
        };
        let value = match (expected, request) {
            ("width", HostRequest::SpriteState { property, .. }) if property == "width" => 2082,
            ("height", HostRequest::SpriteState { property, .. }) if property == "height" => 1114,
            ("client", HostRequest::ClientSize { dimension }) => {
                assert_eq!(dimension, "width");
                1280
            }
            (_, request) => panic!("unexpected host request: {request:?}"),
        };
        vm.resume_host(id, HostResponse::Integer { value }).unwrap();
    }
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["624", "334"]),
        }
    );
}

#[test]
fn array_command_arguments_share_the_expression_scheduler() {
    let mut vm = vm(
        "#DIM A, 5\n@SYSTEM_TITLE\nA:0 = 3\nA:1 = 1\nA:2 = 2\nARRAYSORT A, FORWARD, SLOW(0), SLOW(3)\nSWAP A:SLOW(0), A:SLOW(2)\nSETBIT A:SLOW(0), SLOW(1)\nARRAYREMOVE A, SLOW(1), SLOW(1)\nARRAYSHIFT A, 0, 1 / 0\nARRAYSHIFT A, SLOW(1), SLOW(9), SLOW(0), SLOW(2)\nPRINTVL A:0\nPRINTVL A:1\nRETURN\n@SLOW(V)\n#FUNCTION\n#DIM I\nFOR I, 0, 5\nNEXT\nRETURNF V\n",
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
                if output == text_lines(&["9", "3"]) {
                    return;
                }
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("array command expressions did not complete");
}

#[test]
fn array_targets_keep_their_character_during_suspended_operands() {
    for (command, side, expected) in [
        ("ARRAYSORT CFLAG, FORWARD, 0, SIDE()", 3, "1,2,3 / 6,4,5"),
        ("ARRAYREMOVE CFLAG, 0, SIDE()", 1, "1,2,0 / 6,4,5"),
        ("SWAP CFLAG, CFLAG:SIDE()", 1, "1,3,2 / 6,4,5"),
        ("SWAP CFLAG:SIDE(), CFLAG", 1, "3,6,2 / 1,4,5"),
        ("ARRAYSHIFT CFLAG:SIDE(), 1, 9, 0, 3", 1, "9,3,1 / 6,4,5"),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nCFLAG:0:0 = 3, 1, 2\nCFLAG:1:0 = 6, 4, 5\nTARGET = 0\n{command}\nPRINTFORML {{CFLAG:0:0}},{{CFLAG:0:1}},{{CFLAG:0:2}} / {{CFLAG:1:0}},{{CFLAG:1:1}},{{CFLAG:1:2}}\nRETURN\n@SIDE()\n#FUNCTION\n#DIM I\nTARGET = 1\nFOR I, 0, 3\nNEXT\nRETURNF {side}\n"
        );
        let mut runtime = vm(&source);
        let mut output = Vec::new();
        for _ in 0..500 {
            match runtime.run(1) {
                VmEvent::Yield => {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("{command}: {event:?}"),
            }
        }
        assert_eq!(output, text_lines(&[expected]), "{command}");
    }
}

#[test]
fn array_range_errors_preserve_operand_side_effect_order() {
    for (command, expected_side) in [
        ("ARRAYSORT A, FORWARD, -1, SIDE()", false),
        ("ARRAYSHIFT A, 1, 5, -1, SIDE()", false),
        ("ARRAYREMOVE A, -1, SIDE()", true),
        ("ARRAYSHIFT A, 1, SIDE(), 9, 1", true),
        ("ARRAYSHIFT A, 1, SIDE(), 9, 0", false),
    ] {
        let source = format!(
            "#DIM A, 3\n#DIM N\n@SYSTEM_TITLE\n{command}\nRETURN\n@SIDE()\n#FUNCTION\nN += 1\nRETURNF 1\n"
        );
        let mut runtime = vm(&source);
        let mut stopped = false;
        for _ in 0..100 {
            match runtime.run(1) {
                VmEvent::Yield => {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap()
                }
                VmEvent::Fault { fault } => {
                    assert_eq!(fault.code, "E_ARRAY_RANGE", "{command}");
                    stopped = true;
                    break;
                }
                VmEvent::Halt { .. } if command.ends_with(", 0") => {
                    stopped = true;
                    break;
                }
                event => panic!("{command}: {event:?}"),
            }
        }
        assert!(stopped, "{command}");
        assert_eq!(
            runtime.get(runtime.variable_ids["N"], &[]),
            &Value::Int(i64::from(expected_side)),
            "{command}"
        );
    }
}

#[test]
fn array_continuation_snapshots_validate_captured_targets_and_ranges() {
    for command in [
        "SWAP CFLAG, CFLAG:SIDE()",
        "ARRAYSORT CFLAG, FORWARD, 0, SIDE()",
        "ARRAYSHIFT CFLAG, 1, SIDE(), 9, 1",
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nADDVOIDCHARA\nTARGET = 0\n{command}\nRETURN\n@SIDE()\n#FUNCTION\nRETURNF EXISTFILE(\"test.txt\")\n"
        );
        let mut runtime = vm(&source);
        assert!(
            matches!(runtime.run(1_000), VmEvent::HostRequest { .. }),
            "{command}"
        );
        let mut snapshot = runtime.snapshot();
        Vm::restore(runtime.program.clone(), snapshot.clone()).unwrap();
        let mut changed = false;
        for pending in &mut snapshot.pending_expressions {
            let PendingExpression::Values { continuation, .. } = pending else {
                continue;
            };
            match continuation.as_mut() {
                ExpressionContinuation::SwapRight { left_values, .. } => {
                    left_values.clear();
                    changed = true;
                }
                ExpressionContinuation::ArraySortCount { preceding, .. } => {
                    preceding.clear();
                    changed = true;
                }
                ExpressionContinuation::ArrayShiftFillAfterRange { count, .. } => {
                    *count = Some(0);
                    changed = true;
                }
                _ => {}
            }
        }
        assert!(changed, "{command}");
        assert!(
            matches!(
                Vm::restore(runtime.program.clone(), snapshot),
                Err(SnapshotError::Malformed("pending expression"))
            ),
            "{command}"
        );
    }
}

#[test]
fn repeated_string_parameter_calls_keep_each_argument_value() {
    let mut vm = vm(
        "#DIMS VALUES, 3\n#DIMS RUBY, 3\n#DIM POSITION\n@SYSTEM_TITLE\nCALL APPEND(\"Alpha\", \"A\")\nCALL APPEND(\"Beta\", \"B\")\nCALL APPEND(\"Gamma\", \"C\")\nPRINTFORML %VALUES:0%/%RUBY:0%\nPRINTFORML %VALUES:1%/%RUBY:1%\nPRINTFORML %VALUES:2%/%RUBY:2%\nRETURN\n@APPEND(ARGS:0, ARGS:1)\nVALUES:POSITION = %ARGS:0%\nRUBY:POSITION = %ARGS:1%\nPOSITION++\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..200 {
        match vm.run(10) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["Alpha/A", "Beta/B", "Gamma/C"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("repeated string calls did not complete");
}

#[test]
fn initializes_inferred_dynamic_string_arrays() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW\nRETURN\n@SHOW\n#DIMS DYNAMIC OPTIONS = \"first\", \"second\"\nPRINTSL OPTIONS:0\nPRINTSL OPTIONS:1\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["first", "second"]),
        }
    );
}

#[test]
fn formats_dynamic_string_array_values_through_expression_functions() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL SHOW\nRETURN\n@SHOW\n#DIMS DYNAMIC OPTIONS = \"continue\", \"secondary\"\n#DIMS DYNAMIC TEXT\n#DIMS DYNAMIC FORMATTED\n#DIM I\nFOR I, 0, 2\nTEXT '= OPTIONS:I\nFORMATTED '= @\"%CENTER(@\"[%LABEL(TEXT)%]\",30)%\"\nPRINTSL FORMATTED\nNEXT\nRETURN\n@CENTER(ARGS, ARG)\n#FUNCTIONS\nRETURNF ARGS\n@LABEL(ARGS)\n#FUNCTIONS\nSELECTCASE ARGS\nCASE \"continue\"\nRETURNF \"Continue\"\nCASE \"secondary\"\nRETURNF \"Secondary\"\nENDSELECT\n",
    );
    assert_eq!(
        vm.run(10_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["[Continue]", "[Secondary]"]),
        }
    );
}

#[test]
fn formats_dynamic_string_arrays_with_variable_width_forms() {
    let mut vm = vm(r#"@SYSTEM_TITLE
CALL SHOW
RETURN
@SHOW
#DIMS DYNAMIC OPTIONS = "continue", "secondary"
#DIMS DYNAMIC TEXT
#DIMS DYNAMIC FORMATTED
#DIM I
FOR I, 0, 2
TEXT '= OPTIONS:I
FORMATTED '= @"%CENTER(@"[%LABEL(TEXT)%]",30)%"
PRINTSL FORMATTED
NEXT
RETURN
@CENTER(ARGS, ARG)
#FUNCTIONS
LOCAL = (ARG / 2) - (STRLENS(ARGS) / 2)
ARGS = %"", LOCAL%%ARGS%%"", ((LOCAL + ARG % 2) - (STRLENS(ARGS) % 2))%
RETURNF ARGS
@LABEL(ARGS)
#FUNCTIONS
SELECTCASE ARGS
CASE "continue"
RETURNF "Continue"
CASE "secondary"
RETURNF "Secondary"
ENDSELECT
"#);
    assert_eq!(
        vm.run(10_000),
        VmEvent::OutputBatch {
            ops: text_lines(&[
                "          [Continue]          ",
                "          [Secondary]         ",
            ]),
        }
    );
}

#[test]
fn preserves_static_private_string_arrays_across_function_calls() {
    let mut vm = vm(r#"@SYSTEM_TITLE
LOCAL = REGISTRY("MAKE", "a-b")
PRINTVL REGISTRY("GET", "a.b")
LOCAL = REGISTRY("MAKE", "a.b")
PRINTVL REGISTRY("GET", "a.b")
PRINTVL REGISTRY("GET", "a.b")
RETURN
@REGISTRY(COMMAND, NAME)
#FUNCTION
#DIMS COMMAND
#DIMS NAME
#DIMS NAMES, 8
#DIM COUNT
SELECTCASE COMMAND
CASE "MAKE"
    COUNT++
    NAMES:COUNT = %NAME%
CASE "GET"
    RETURNF FINDELEMENT(NAMES, ESCAPE(NAME), 1, , 1)
ENDSELECT
"#);
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1", "2", "2"]),
        }
    );
}

#[test]
fn empty_searches_evaluate_the_operand_and_validate_regex() {
    let mut runtime = vm(
        "#DIM A, 3\n#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nPRINTVL FINDELEMENT(A, SIDE(), 0, 0)\nPRINTVL FINDLASTELEMENT(A, SIDE(), 1, 0)\nPRINTVL FINDCHARA(ABL:0:0, SIDE(), 0, 0)\nPRINTVL FINDLASTCHARA(ABL:0:0, SIDE(), 0, 0)\nPRINTVL N\nRETURN\n@SIDE()\n#FUNCTION\nN += 1\nRETURNF 0\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1", "-1", "-1", "-1", "4"])
        }
    );

    let mut runtime = vm(
        "#DIMS NAMES, 3\n#DIMS PATTERN\n@SYSTEM_TITLE\nPATTERN = \"[\"\nPRINTVL FINDELEMENT(NAMES, PATTERN, 0, 0)\nRETURN\n",
    );
    assert!(
        matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_ARRAY_FIND_REGEX")
    );

    for expression in [
        "FINDELEMENT(A, SIDE(), -1, 0)",
        "FINDCHARA(ABL:0:0, SIDE(), -1, 0)",
    ] {
        let source = format!(
            "#DIM A, 3\n#DIM N\n@SYSTEM_TITLE\nADDVOIDCHARA\nLOCAL = {expression}\nRETURN\n@SIDE()\n#FUNCTION\nN += 1\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        assert!(matches!(runtime.run(1_000), VmEvent::Fault { .. }));
        assert_eq!(runtime.integer_variable("N"), 0);
    }
}

#[test]
fn character_scan_endpoints_follow_operand_evaluation_order_after_restore() {
    for (expression, expected) in [
        ("SUMCARRAY(CFLAG:0, GROW())", "10"),
        ("SUMCARRAY(CFLAG:0, GROW(), 2)", "10"),
        ("MAXCARRAY(CFLAG:0, GROW())", "7"),
        ("MINCARRAY(CFLAG:0, GROW())", "3"),
        ("CMATCH(CFLAG:0, 7, GROW())", "1"),
        ("INRANGECARRAY(CFLAG:0, 5, 9, GROW())", "1"),
        ("FINDCHARA(CFLAG:0, 7, GROW())", "-1"),
        ("FINDLASTCHARA(CFLAG:0, 7, GROW())", "-1"),
    ] {
        let source = format!(
            "#DIM N\n@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nCFLAG:0:0 = 3\nPRINTVL {expression}\nPRINTVL N\nRETURN\n@GROW()\n#FUNCTION\nN += 1\nADDVOIDCHARA\nCFLAG:1:0 = 7\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        let mut restored = false;
        let mut output = Vec::new();
        for _ in 0..10_000 {
            let event = runtime.run(1);
            if !restored && runtime.data.character_count == 2 {
                runtime = Vm::restore(runtime.program.clone(), runtime.snapshot())
                    .expect("restore character scan operand");
                restored = true;
            }
            match event {
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event for {expression}: {event:?}"),
            }
        }
        assert!(restored, "operand did not suspend for {expression}");
        assert_eq!(output, text_lines(&[expected, "1"]), "{expression}");
        assert!(runtime.halted, "{expression}");
    }
}

#[test]
fn character_aggregate_ranges_validate_after_fixed_index_effects() {
    for (expression, expected) in [
        ("SUMCARRAY(CFLAG:0:GROW(), 0, 2)", "10"),
        ("MAXCARRAY(CFLAG:0:GROW(), 0, 2)", "7"),
        ("CMATCH(CFLAG:0:GROW(), 7, 0, 2)", "1"),
        ("INRANGECARRAY(CFLAG:0:GROW(), 5, 9, 0, 2)", "1"),
        ("SUMCARRAY(CFLAG:0:GROW(), 0)", "3"),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nCFLAG:0:0 = 3\nPRINTVL {expression}\nRETURN\n@GROW()\n#FUNCTION\nADDVOIDCHARA\nCFLAG:1:0 = 7\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        assert_eq!(
            runtime.run(1_000),
            VmEvent::OutputBatch {
                ops: text_lines(&[expected]),
            },
            "{expression}"
        );
    }

    for (expression, code) in [
        ("SUMCARRAY(CFLAG:0, SHRINK())", "E_ARRAY_AGGREGATE_RANGE"),
        ("CMATCH(CFLAG:0, 0, SHRINK())", "E_ARRAY_COUNT_RANGE"),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nPRINTVL {expression}\nRETURN\n@SHRINK()\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        assert!(
            matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == code),
            "{expression}"
        );
    }
}

#[test]
fn character_scans_reject_slots_removed_by_the_match_operand() {
    for expression in [
        "CMATCH(CFLAG:0, SHRINK())",
        "FINDCHARA(CFLAG:0, SHRINK())",
        "FINDLASTCHARA(CFLAG:0, SHRINK())",
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nCFLAG:0:0 = 3\nPRINTVL {expression}\nRETURN\n@SHRINK()\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n"
        );
        let mut runtime = vm(&source);
        assert!(
            matches!(runtime.run(1_000), VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE"),
            "{expression}"
        );
    }

    let mut runtime = vm(
        "@SYSTEM_TITLE\nDELALLCHARA\nADDVOIDCHARA\nTARGET = 0\nPRINTVL FINDCHARA(CFLAG:0, SHRINK(), 0, 0)\nPRINTVL CHARANUM\nRETURN\n@SHRINK()\n#FUNCTION\nDELALLCHARA\nRETURNF 0\n",
    );
    assert_eq!(
        runtime.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["-1", "0"]),
        }
    );
}

#[test]
fn enumfiles_checks_directory_before_evaluating_other_arguments() {
    let source = "#DIM N\n@SYSTEM_TITLE\nPRINTVL ENUMFILES(\"dir\", SIDE(), SIDE2())\nPRINTVL N\nRETURN\n@SIDE()\n#FUNCTIONS\nN += 1\nRETURNF \"*\"\n@SIDE2()\n#FUNCTION\nN += 10\nRETURNF 1\n";
    for exists in [false, true] {
        let mut vm = vm(source);
        let VmEvent::HostRequest {
            id,
            request: HostRequest::DirectoryExists { path },
        } = vm.run(100)
        else {
            panic!("expected directory-existence request");
        };
        assert_eq!(path, "dir");
        vm.resume_host(
            id,
            HostResponse::Integer {
                value: i64::from(exists),
            },
        )
        .unwrap();
        if exists {
            let VmEvent::HostRequest {
                id,
                request: HostRequest::ListFiles { path, recursive },
            } = vm.run(1_000)
            else {
                panic!("expected file-list request");
            };
            assert_eq!(path, "dir");
            assert!(recursive);
            assert_eq!(vm.integer_variable("N"), 11);
            vm.resume_host(
                id,
                HostResponse::Paths {
                    paths: Vec::new(),
                    found: true,
                },
            )
            .unwrap();
        }
        assert_eq!(
            vm.run(1_000),
            VmEvent::OutputBatch {
                ops: text_lines(if exists { &["0", "11"] } else { &["-1", "0"] })
            }
        );
    }
}

#[test]
fn caches_repeated_array_search_patterns() {
    let mut vm = vm(
        "#DIMS NAMES, 3\n@SYSTEM_TITLE\nNAMES:0 = \"alpha\"\nNAMES:1 = \"beta\"\nPRINTVL FINDELEMENT(NAMES, \"^beta$\", 0, 3, 1)\nPRINTVL FINDELEMENT(NAMES, \"^beta$\", 0, 3, 1)\nRETURN\n",
    );
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    assert_eq!(vm.regex_cache.len(), 1);
}

#[test]
fn invalidates_array_search_results_after_writes() {
    let mut vm = vm(
        "#DIMS NAMES, 3\n@SYSTEM_TITLE\nNAMES:0 = \"alpha\"\nNAMES:1 = \"beta\"\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"beta\"), 0, 3, 1)\nNAMES:0 = \"beta\"\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"beta\"), 0, 3, 1)\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "0"]),
        }
    );
}

#[test]
fn single_cell_writes_retain_only_valid_search_results() {
    let mut vm = vm(
        "#DIMS NAMES, 5\n@SYSTEM_TITLE\nNAMES:0 = \"a\"\nNAMES:1 = \"needle\"\nNAMES:2 = \"a\"\nNAMES:3 = \"needle\"\nNAMES:4 = \"z\"\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"needle\"), 0, , 1)\nPRINTVL FINDLASTELEMENT(NAMES, ESCAPE(\"needle\"), 0, , 1)\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"absent\"), 0, , 1)\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"needle\"), 2, 3, 1)\nPRINTVL FINDELEMENT(NAMES, \"^needle$\", 0, , 1)\nINPUT\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "3", "-1", "-1", "1"]),
        }
    );
    let variable = vm.variable_ids["NAMES"];
    let count = |vm: &Vm| {
        let cache = vm.array_find_cache.get(&variable);
        let entries = cache.map_or(0, |cache| cache.entries.len());
        assert_eq!(vm.array_find_cache_entries, entries);
        let bytes: usize = cache
            .into_iter()
            .flat_map(|cache| cache.entries.keys())
            .map(|key| {
                super::super::collection_builtin::array_find_cache_key_bytes(key)
                    + std::mem::size_of::<i64>()
            })
            .sum();
        assert_eq!(vm.array_find_cache_bytes, bytes);
        assert_eq!(cache.map_or(0, |cache| cache.bytes), bytes);
        entries
    };
    assert_eq!(count(&vm), 5);
    vm.set_internal(variable, vec![2], Value::string("a"));
    assert_eq!(count(&vm), 5);
    vm.set_internal(variable, vec![4], Value::string("z2"));
    assert_eq!(count(&vm), 5);
    vm.set_internal(variable, vec![0], Value::string("needle"));
    assert_eq!(count(&vm), 3);
    vm.set_internal(variable, vec![3], Value::string("z"));
    assert_eq!(count(&vm), 2);
}

#[test]
fn searches_escaped_literals_without_compiling_regexes() {
    let mut vm = vm(
        "#DIMS NAMES, 3\n@SYSTEM_TITLE\nNAMES:0 = \"a.b\"\nNAMES:1 = \"axb\"\nPRINTVL FINDELEMENT(NAMES, ESCAPE(\"a.b\"), 0, 3, 1)\nRETURN\n",
    );
    assert!(matches!(vm.run(1_000), VmEvent::OutputBatch { .. }));
    assert!(vm.regex_cache.is_empty());
}

#[test]
fn string_match_preserves_distinct_unpaired_utf16_units() {
    let mut vm = vm(
        "#DIMS VALUES, 2\n@SYSTEM_TITLE\nVALUES:0 = UNICODE(55296)\nVALUES:1 = UNICODE(55297)\nPRINTVL MATCH(VALUES, UNICODE(55297))\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn strjoin_preserves_utf16_units_through_expression_calls() {
    let mut vm = vm(
        "#DIMS VALUES, 3\n@SYSTEM_TITLE\nVALUES:0 = UNICODE(55296)\nVALUES:1 = UNICODE(55297)\nVALUES:2 = UNICODE(55299)\nPRINTSL STRJOIN(VALUES, DELIMITER())\nRETURN\n@DELIMITER\n#FUNCTIONS\nRETURNF UNICODE(55298)\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(1_000) else {
        panic!("expected STRJOIN output");
    };
    assert!(ops.iter().any(|op| {
        matches!(op, OutputOp::Text { text } if text.to_utf16() == [55296, 55298, 55297, 55298, 55299])
    }));
}

#[test]
fn strjoin_accepts_integer_arrays() {
    let mut vm = vm(
        "#DIM VALUES, 3\n@SYSTEM_TITLE\nVALUES = 10, 20, 30\nPRINTSL STRJOIN(VALUES, \"-\")\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["10-20-30"]),
        }
    );
}

#[test]
fn data_table_row_add_restores_its_time_point_continuation() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nPRINTVL DT_ROW_ADD(\"db\")\nPRINTVL DT_ROW_LENGTH(\"db\")\nRETURN\n",
    );
    let (id, request) = loop {
        match vm.run(100) {
            VmEvent::HostRequest { id, request } => break (id, request),
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
            event => panic!("unexpected event: {event:?}"),
        }
    };
    assert_eq!(request, HostRequest::TimePoint);
    let program = vm.program.clone();
    vm = Vm::restore(program, vm.snapshot()).expect("restore TimePoint continuation");
    vm.resume_host(
        id,
        HostResponse::Integer {
            value: 638_896_320_000_000_000,
        },
    )
    .unwrap();
    let mut output = Vec::new();
    for _ in 0..20 {
        match vm.run(100) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["638896320000000000", "1"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("restored TimePoint continuation did not halt");
}

#[test]
fn data_table_select_recompiles_cached_queries_after_schema_changes() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_COLUMN_ADD(\"db\", \"a\", \"int64\")\nRESULT = DT_COLUMN_ADD(\"db\", \"b\", \"int64\")\nRESULT = DT_ROW_ADD(\"db\", \"a\", 0, \"b\", 1)\nPRINTVL DT_SELECT(\"db\", \"b = 1\")\nRESULT = DT_COLUMN_REMOVE(\"db\", \"a\")\nPRINTVL DT_SELECT(\"db\", \"b = 1\")\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => vm
                .resume_host(id, HostResponse::Integer { value: 1 })
                .expect("resume DT row add"),
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("cached DT_SELECT schema sequence did not halt");
}

#[test]
fn data_table_select_uses_an_indexed_array_as_the_backing_target() {
    let mut vm = vm(
        "#DIM IDS, 4\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_ROW_ADD(\"db\")\nPRINTVL DT_SELECT(\"db\",,, IDS:1)\nPRINTVL IDS:0\nRETURN\n",
    );
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(100) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => vm
                .resume_host(id, HostResponse::Integer { value: 1 })
                .expect("resume DT row add"),
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1"]));
                return;
            }
            event => panic!("unexpected indexed DT_SELECT event: {event:?}"),
        }
    }
    panic!("indexed DT_SELECT did not halt");
}

#[test]
fn strdata_assigns_joined_data_lists() {
    let mut vm = vm(
        "#DIMS PICK\n@SYSTEM_TITLE\nSTRDATA PICK\nDATALIST\nDATA first\nDATAFORM value={2 + 3}\nENDLIST\nENDDATA\nPRINTSL PICK\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "first\nvalue=5".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn legacy_local_arrays_are_persistent_and_function_private() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nCALL FIRST\nCALL FIRST\nCALL SECOND\nCALL FIRST\nRETURN\n\
         @FIRST\n#LOCALSIZE 2\nLOCAL:1 += 1\nPRINTVL LOCAL:1\nRETURN\n\
         @SECOND\n#LOCALSIZE 2\nLOCAL:1 += 1\nPRINTVL LOCAL:1\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "2", "1", "3"])
        }
    );
}

#[test]
fn split_keeps_empty_fields_and_swap_evaluates_targets_once() {
    let mut vm = vm(
        "#DIMS PARTS, 5\n@SYSTEM_TITLE\nSPLIT \"a,,b\", \",\", PARTS\nX = 1\nY = 2\nSWAP X, Y\nPRINTFORML {RESULT}:<%PARTS:0%>:<%PARTS:1%>:<%PARTS:2%> {X}/{Y}\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "3:<a>:<>:<b> 2/1".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn swap_validates_both_targets_before_mutating_either() {
    let mut vm =
        vm("#DIM VALUES, 2\n@SYSTEM_TITLE\nVALUES:0 = 1\nSWAP VALUES:0, VALUES:3\nRETURN\n");
    let variable = vm.variable_ids["VALUES"];
    let VmEvent::Fault { fault } = vm.run(100) else {
        panic!("expected an index fault");
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
    assert_eq!(vm.get(variable, &[0]), &Value::Int(1));
}

#[test]
fn array_sort_quoted_order_defaults_to_forward() {
    let mut vm = vm(
        "#DIM VALUES, 3\n@SYSTEM_TITLE\nVALUES = 3, 1, 2\nARRAYSORT VALUES, \"BACK\", 1, 1\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2}\nARRAYSORT VALUES, BACK\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2}\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1,2,3", "3,2,1"])
        }
    );
}

#[test]
fn array_commands_ignore_noncharacter_element_targets() {
    let mut vm = vm(
        "#DIM VALUES, 3\n@SYSTEM_TITLE\nVALUES:0 = 3\nVALUES:1 = 1\nVALUES:2 = 2\nARRAYSORT VALUES:2\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2}\nRETURN\n",
    );
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("expected sorted array output");
    };
    assert_eq!(output_text(&ops), "1,2,3");
}

#[test]
fn array_sorts_keep_raw_utf16_keys_transitively_ordered() {
    let mut vm = vm("#DIMS VALUES, 3\n\
         #DIMS KEY, 3\n\
         #DIM ATTACHED, 3\n\
         @SYSTEM_TITLE\n\
         VALUES:0 '= \"C\" + UNICODE(0xD800)\n\
         VALUES:1 '= \"B\"\n\
         VALUES:2 '= \"a\"\n\
         ARRAYSORT VALUES\n\
         KEY:0 '= \"C\" + UNICODE(0xD800)\n\
         KEY:1 '= \"B\"\n\
         KEY:2 '= \"a\"\n\
         ATTACHED = 30, 20, 10\n\
         RESULT = ARRAYMSORT(KEY, ATTACHED)\n\
         RETURN\n");
    assert!(matches!(vm.run(200), VmEvent::Halt { .. }));

    let values = vm.variable_ids["VALUES"];
    assert_eq!(vm.get(values, &[0]), &Value::String("a"));
    assert_eq!(vm.get(values, &[1]), &Value::String("B"));
    assert_eq!(
        vm.get(values, &[2]),
        &Value::String(brera_core::EraString::from_utf16([b'C' as u16, 0xd800]))
    );

    let key = vm.variable_ids["KEY"];
    let attached = vm.variable_ids["ATTACHED"];
    assert_eq!(vm.get(key, &[0]), &Value::String("a"));
    assert_eq!(vm.get(key, &[1]), &Value::String("B"));
    assert_eq!(
        vm.get(key, &[2]),
        &Value::String(brera_core::EraString::from_utf16([b'C' as u16, 0xd800]))
    );
    assert_eq!(vm.get(attached, &[0]), &Value::Int(10));
    assert_eq!(vm.get(attached, &[1]), &Value::Int(20));
    assert_eq!(vm.get(attached, &[2]), &Value::Int(30));
}

#[test]
fn split_accepts_and_ignores_destination_indices() {
    let mut vm = vm("#DIMS PARTS, 5\n\
         #DIM CALLS\n\
         @SYSTEM_TITLE\n\
         SPLIT \"a,b\", \",\", PARTS:INDEX()\n\
         PRINTFORML {RESULT}:{CALLS}:<%PARTS:0%>:<%PARTS:1%>\n\
         RETURN\n\
         @INDEX\n\
         #FUNCTION\n\
         CALLS++\n\
         RETURNF 3\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "2:0:<a>:<b>".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn split_preserves_raw_utf16_source_and_separator_units() {
    let mut vm = vm("#DIMS PARTS, 4\n\
         @SYSTEM_TITLE\n\
         SPLIT UNICODE(0xD800) + UNICODE(44) + UNICODE(0xDC00), UNICODE(44), PARTS\n\
         PRINTVL ALLSAMES(PARTS:0, UNICODE(0xD800))\n\
         PRINTVL ALLSAMES(PARTS:1, UNICODE(0xDC00))\n\
         SPLIT \"a\" + UNICODE(0xD800) + \"b\", UNICODE(0xDC00), PARTS\n\
         PRINTVL RESULT\n\
         PRINTVL ALLSAMES(PARTS:0, \"a\" + UNICODE(0xD800) + \"b\")\n\
         SPLIT \"a,b\", \"\", PARTS\n\
         PRINTVL RESULT\n\
         RETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "1", "1", "1", "1"]),
        }
    );
}

#[test]
fn copies_arrays_and_repeats_strings() {
    let mut vm = vm("#DIM SOURCE, 3\n\
             #DIM DESTINATION, 2\n\
             #DIMS TEXT = \"ab\"\n\
             @SYSTEM_TITLE\n\
             SOURCE = 4, 5, 6\n\
             CALL COPY(SOURCE, DESTINATION)\n\
             PRINTFORML {DESTINATION:0}/{DESTINATION:1} %TEXT * 3%\n\
             RETURN\n\
             @COPY(SOURCE, DESTINATION)\n\
             #DIM REF SOURCE\n\
             #DIM REF DESTINATION\n\
             ARRAYCOPY \"SOURCE\", \"DESTINATION\"\n\
             RETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "4/5 ababab".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn arraycopy_supports_sparse_backing_storage() {
    let mut vm = vm("#DIM SOURCE, 3\n\
             #DIM DESTINATION, 2\n\
             @SYSTEM_TITLE\n\
             SOURCE = 4, 5, 6\n\
             ARRAYCOPY \"SOURCE\", \"DESTINATION\"\n\
             PRINTFORML {DESTINATION:0}/{DESTINATION:1}\n\
             RETURN\n");
    let source = vm.variable_ids["SOURCE"] as usize;
    let destination = vm.variable_ids["DESTINATION"] as usize;
    vm.data.dense_variables[source] = None;
    vm.data.dense_variables[destination] = None;
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["4/5"]),
        }
    );
}

#[test]
fn arraycopy_transfers_sparse_defaults_and_exceptions_without_scanning_extent() {
    let mut vm = vm(
        "#DIM SOURCE, 1000000\n#DIM DESTINATION, 1000000\n@SYSTEM_TITLE\nARRAYCOPY \"SOURCE\", \"DESTINATION\"\nARRAYCOPY \"SOURCE\", \"SOURCE\"\nRETURN\n",
    );
    let source = vm.variable_ids["SOURCE"];
    let destination = vm.variable_ids["DESTINATION"];
    assert!(vm.data.dense_variables[source as usize].is_none());
    assert!(vm.data.dense_variables[destination as usize].is_none());

    vm.data.variables[source as usize] = Value::Int(2);
    vm.data
        .sparse_defaults
        .insert(source, Vec::new(), vec![500_000], Value::Int(7));
    vm.set_internal(source, vec![1], Value::Int(9));
    vm.set_internal(source, vec![600_000], Value::Int(3));

    vm.data.variables[destination as usize] = Value::Int(-1);
    vm.data
        .sparse_defaults
        .insert(destination, Vec::new(), vec![1_000_000], Value::Int(4));
    vm.set_internal(destination, vec![100], Value::Int(5));

    assert!(matches!(vm.run(100), VmEvent::Halt { .. }));
    assert_eq!(vm.get(destination, &[0]), &Value::Int(7));
    assert_eq!(vm.get(destination, &[1]), &Value::Int(9));
    assert_eq!(vm.get(destination, &[500_000]), &Value::Int(2));
    assert_eq!(vm.get(destination, &[600_000]), &Value::Int(3));
    assert_eq!(vm.get(destination, &[100]), &Value::Int(7));

    assert_eq!(vm.get(source, &[1]), &Value::Int(9));
}

#[test]
fn removes_sorts_and_shifts_array_ranges() {
    let mut vm = vm("#DIM VALUES, 6\n\
             @SYSTEM_TITLE\n\
             VALUES = 3, 1, 4, 2, 5, 0\n\
             CALL MUTATE(VALUES)\n\
             PRINTFORML {VALUES:0}/{VALUES:1}/{VALUES:2}/{VALUES:3}/{VALUES:4}/{VALUES:5}\n\
             RETURN\n\
             @MUTATE(VALUES)\n\
             #DIM REF VALUES\n\
             ARRAYSORT VALUES, FORWARD, 1, 4\n\
             ARRAYREMOVE VALUES, 2, 2\n\
             ARRAYSHIFT VALUES, 2, -1, 1, 4\n\
             RETURN\n");
    assert_eq!(
        vm.run(200),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "3/-1/-1/1/5/0".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn arrayremove_preserves_the_string_end_boundary() {
    for source in [
        "#DIMS VALUES, 2\n@SYSTEM_TITLE\nVALUES:0 = \"a\"\nVALUES:1 = \"b\"\nARRAYREMOVE VALUES, 2, 1\nARRAYREMOVE VALUES, 2, 0\nPRINTFORML [{VALUES:0}][{VALUES:1}]\nRETURN\n",
        "@SYSTEM_TITLE\nCALL OWNER\nRETURN\n@OWNER\n#DIMS DYNAMIC VALUES, 2\nVALUES:0 = \"a\"\nVALUES:1 = \"b\"\nCALL REMOVE, VALUES\nPRINTFORML [{VALUES:0}][{VALUES:1}]\nRETURN\n@REMOVE(DATA)\n#DIMS REF DATA\nARRAYREMOVE DATA, 2, 1\nARRAYREMOVE DATA, 2, 0\nRETURN\n",
    ] {
        let mut runtime = vm(source);
        assert_eq!(
            runtime.run(1_000),
            VmEvent::OutputBatch {
                ops: text_lines(&["[a][b]"]),
            }
        );
        assert!(matches!(runtime.run(1_000), VmEvent::Halt { .. }));
    }
    for declaration in ["DIM", "DIMS"] {
        for start in [2, 3] {
            if declaration == "DIMS" && start == 2 {
                continue;
            }
            let mut runtime = vm(&format!(
                "#{declaration} VALUES, 2\n@SYSTEM_TITLE\nARRAYREMOVE VALUES, {start}, 1\nRETURN\n"
            ));
            assert!(
                matches!(runtime.run(100), VmEvent::Fault { fault } if fault.code == "E_ARRAY_RANGE")
            );
        }
    }
}

#[test]
fn arrayremove_narrows_start_and_count_before_range_checks() {
    for (start, count, expected) in [
        (1_i64, 1_i64, "1,3,0"),
        (4_294_967_297, 1, "1,3,0"),
        (0, 4_294_967_297, "2,3,0"),
        (0, -4_294_967_295, "2,3,0"),
    ] {
        let mut runtime = vm(&format!(
            "#DIM VALUES, 3\n@SYSTEM_TITLE\nVALUES = 1, 2, 3\nARRAYREMOVE VALUES, {start}, {count}\nPRINTFORML {{VALUES:0}},{{VALUES:1}},{{VALUES:2}}\nRETURN\n"
        ));
        assert_eq!(
            runtime.run(100),
            VmEvent::OutputBatch {
                ops: text_lines(&[expected]),
            },
            "start={start}, count={count}"
        );
    }
}

#[test]
fn indexed_named_parameters_bind_distinct_array_elements() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL SHOW(\"map\", 1, 2, 3)\nRETURN\n\
         @SHOW(LINE, CITIES:0 = -1, CITIES:1 = -1, CITIES:2 = -1)\n\
         #DIMS LINE\n#DIM CITIES, 3\n\
         PRINTFORML %LINE%:{CITIES:0},{CITIES:1},{CITIES:2}\nRETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["map:1,2,3"])
        }
    );
}

#[test]
fn form_string_regex_escapes_reach_regex_builtins() {
    let mut vm = vm(r#"@SYSTEM_TITLE
PRINTVL STRCOUNT("G", @"\\w")
RETURN
"#);
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
}

#[test]
fn html_tag_split_writes_sparse_string_arrays() {
    let mut vm = vm("@SYSTEM_TITLE\n#DIMS PARTS, 8\n#DIM COUNT\n\
         HTML_TAGSPLIT \"<button value='7'>A</button>\", PARTS, COUNT\n\
         PRINTFORML {COUNT}|%PARTS:0%|%PARTS:1%|%PARTS:2%\nRETURN\n");
    let parts = vm
        .program
        .variables
        .iter()
        .position(|name| name.ends_with("_PARTS"))
        .expect("local PARTS variable");
    vm.data.dense_variables[parts] = None;
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["3|<button value='7'>|A|</button>"])
        }
    );
}

#[test]
fn html_tag_split_preserves_raw_utf16_results_and_trailing_entries() {
    let mut vm = vm("#DIMS PARTS, 4\n#DIMS TAG, 3\n#DIMS VALUE\n#DIM COUNT\n\
         @SYSTEM_TITLE\nTAG:0 = \"<b>\"\nTAG:1 = UNICODE(55296)\nTAG:2 = \"</b>\"\n\
         VALUE = STRJOIN(TAG, \"\")\nPARTS:3 = \"tail\"\n\
         HTML_TAGSPLIT VALUE, PARTS, COUNT\nPRINTVL COUNT\n\
         PRINTVL STRLENSU(PARTS:1)\nPRINTVL CHARATU(PARTS:1, 0) == UNICODE(55296)\n\
         PRINTVL PARTS:3 == \"tail\"\nRETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "1", "1", "1"]),
        }
    );
}

#[test]
fn reference_parameters_alias_arrays_across_nested_calls() {
    let mut vm = vm("#DIM DATA, 3\n\
             #DIM SCALAR\n\
             @SYSTEM_TITLE\n\
             CALL OUTER(DATA)\n\
             CALL SET_SCALAR(SCALAR)\n\
             PRINTVL DATA:0\n\
             PRINTVL DATA:1\n\
             PRINTVL DATA:2\n\
             PRINTVL SCALAR\n\
             RETURN\n\
             @OUTER(DATA)\n\
             #DIM REF DATA\n\
             DATA:0 = 4\n\
             CALL INNER(DATA)\n\
             RETURN\n\
             @INNER(DATA)\n\
             #DIM REF DATA\n\
             DATA:1 = VARSIZE(\"DATA\")\n\
             DATA:2 = 6\n\
             RETURN\n\
             @SET_SCALAR(SCALAR)\n\
             #DIM REF SCALAR\n\
             SCALAR:0 = 8\n\
             RETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["4", "3", "6", "8"])
        }
    );
    assert!(vm.snapshot().reference_bindings.is_empty());
}

#[test]
fn reference_parameters_preserve_dynamic_local_array_storage() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         CALL OUTER\n\
         RETURN\n\
         @OUTER\n\
         VARI BUFFER, 1\n\
         BUFFER:0 = 5\n\
         CALL INNER(BUFFER, BUFFER)\n\
         PRINTVL BUFFER:0\n\
         RETURN\n\
         @INNER(DATA, ALIAS)\n\
         #DIM REF DATA\n\
         #DIM REF ALIAS\n\
         PRINTVL DATA:0\n\
         ALIAS:0 = 9\n\
         RETURN\n");
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["5", "9"])
        }
    );
}

#[test]
fn recursive_reference_parameters_keep_invocation_owned_dynamic_arrays() {
    let mut vm = vm(
        "#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT\nPRINTVL ROOT:0\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\n\
         BUFFER:0 = ARG\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nELSE\nDATA:0 = 77\nENDIF\nPRINTVL BUFFER:0\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "77", "0"])
        }
    );
}

#[test]
fn recursive_reference_storage_survives_snapshot_restore() {
    let mut vm = vm(
        "#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT\nPRINTVL ROOT:0\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\n\
         BUFFER:0 = ARG\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nELSE\nINPUT\nDATA:0 = 77\nENDIF\nPRINTVL BUFFER:0\nRETURN\n",
    );
    let generation = run_to_input(&mut vm);
    let snapshot = vm.snapshot();
    assert_eq!(snapshot.reference_storage_bindings.len(), 1);
    assert_eq!(snapshot.reference_storages.len(), 1);
    let mut restored = Vm::restore(vm.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        restored.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "77", "0"])
        }
    );
}

#[test]
fn recursive_sparse_reference_aliases_survive_mutation_and_restore() {
    let mut original = vm(
        "#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 65536\n#DIM REF DATA\n#DIM REF ALIAS\n\
         IF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nPRINTFORML {BUFFER:10},{BUFFER:11},{BUFFER:299}\n\
         ELSE\nFOR LOCAL, 0, 300\nDATA:LOCAL = LOCAL + 1\nNEXT\nREF ALIAS, DATA\nINPUT\n\
         PRINTFORML {DATA:0},{DATA:149},{DATA:299}\nALIAS:10 = 0\nDATA:299 = 777\nINPUT\nVARSET DATA, 0, 0, 100\nDATA:10 = 5\n\
         PRINTFORML {DATA:10},{DATA:11},{DATA:299}\nENDIF\nRETURN\n",
    );
    let generation = run_to_input(&mut original);
    let restored = Vm::restore(original.program.clone(), original.snapshot()).unwrap();
    for mut runtime in [original, restored] {
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            runtime.run(10_000),
            VmEvent::OutputBatch {
                ops: text_lines(&["1,150,300"]),
            }
        );
        let generation = run_to_input(&mut runtime);
        let mut runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
        runtime.resume_input(generation, Value::Int(0)).unwrap();
        assert_eq!(
            runtime.run(10_000),
            VmEvent::OutputBatch {
                ops: text_lines(&["5,0,777", "5,0,777"]),
            }
        );
    }
}

#[test]
fn recursive_reference_bulk_operations_use_the_parent_backing_array() {
    let mut vm = vm(
        "#DIM ROOT, 3\n@SYSTEM_TITLE\nCALL BRIDGE, 2, ROOT\nPRINTFORML {ROOT:0},{ROOT:1},{ROOT:2}\nRETURN\n\
         @BRIDGE(ARG, DATA)\n#DIM REF DATA\nCALL RECURSE, ARG, DATA\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 3\n#DIM DYNAMIC COPY, 3\n#DIM DUMMY\n#DIM REF DATA\n#DIM REF ALIAS\nBUFFER = ARG, 0, 0\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nELSE\nREF ALIAS, DATA\nDATA = 3, 1, 2\nARRAYMSORT DATA, ALIAS\nPRINTFORML {DATA:0},{DATA:1},{DATA:2}\nDUMMY = VARSETEX(\"DATA\", 7)\nARRAYCOPY \"DATA\", \"COPY\"\nPRINTFORML {COPY:0},{COPY:1},{COPY:2}\nDUMMY = VARSETEX(\"DATA\")\nPRINTFORML {DATA:0},{DATA:1},{DATA:2}\nDATA:1 = 77\nENDIF\nPRINTFORML {BUFFER:0},{BUFFER:1},{BUFFER:2}\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1,2,3", "7,7,7", "0,0,0", "1,0,0", "0,77,0", "0,0,0"])
        }
    );
    assert!(vm.data.reference_storages.is_empty());
}

#[test]
fn recursive_sparse_reference_arraycopy_preserves_defaults_and_entry_order() {
    for strings in [false, true] {
        let source = if strings {
            "#DIMS SOURCE, 4\n@SYSTEM_TITLE\nSOURCE:0=\"new0\"\nSOURCE:1=\"base\"\nSOURCE:2=\"new2\"\nCALL RECURSE, 2, SOURCE\nRETURN\n\
             @RECURSE(ARG, DATA)\n#DIMS REF DATA\n#DIMS DYNAMIC BUFFER, 65536\n\
             IF ARG == 2\nBUFFER:9=\"old9\"\nBUFFER:2=\"old2\"\nBUFFER:8=\"old8\"\nCALL RECURSE, 1, BUFFER\n\
             ELSE\nINPUT\nARRAYCOPY \"SOURCE\", \"DATA\"\nARRAYCOPY \"DATA\", \"DATA\"\nINPUT\nENDIF\nRETURN\n"
        } else {
            "#DIM SOURCE, 4\n@SYSTEM_TITLE\nSOURCE:0=7\nSOURCE:1=5\nSOURCE:2=4\nCALL RECURSE, 2, SOURCE\nRETURN\n\
             @RECURSE(ARG, DATA)\n#DIM REF DATA\n#DIM DYNAMIC BUFFER, 65536\n\
             IF ARG == 2\nBUFFER:9=9\nBUFFER:2=2\nBUFFER:8=8\nCALL RECURSE, 1, BUFFER\n\
             ELSE\nINPUT\nARRAYCOPY \"SOURCE\", \"DATA\"\nARRAYCOPY \"DATA\", \"DATA\"\nINPUT\nENDIF\nRETURN\n"
        };
        let mut original = vm(source);
        let generation = run_to_input(&mut original);
        assert_eq!(original.data.reference_storages.len(), 1);
        let storage = *original.data.reference_storages.keys().next().unwrap();
        let value = |number: i64| {
            if strings {
                Value::Text(match number {
                    0 => "".into(),
                    2 => "old2".into(),
                    4 => "new2".into(),
                    5 => "base".into(),
                    7 => "new0".into(),
                    8 => "old8".into(),
                    9 => "old9".into(),
                    _ => unreachable!(),
                })
            } else {
                Value::Int(number)
            }
        };
        let state = original
            .data
            .reference_storages
            .get_mut(&storage)
            .unwrap()
            .frame_mut();
        assert!(state.dense.is_none());
        state.sparse = vec![
            (vec![9], value(9)),
            (vec![2], value(2)),
            (vec![8], value(8)),
        ];
        state.sparse_defaults = vec![(vec![], vec![16], value(5))];
        let snapshot = original.snapshot();
        let restored = Vm::restore(original.program.clone(), snapshot).unwrap();
        for mut runtime in [original, restored] {
            runtime.resume_input(generation, Value::Int(0)).unwrap();
            run_to_input(&mut runtime);
            let state = &runtime.data.reference_storages[&storage].frame;
            assert_eq!(state.sparse_defaults, vec![(vec![], vec![16], value(5))]);
            assert_eq!(
                state.sparse,
                vec![
                    (vec![9], value(9)),
                    (vec![2], value(4)),
                    (vec![8], value(8)),
                    (vec![0], value(7)),
                    (vec![3], value(0)),
                ]
            );
            Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
        }
    }
}

#[test]
fn recursive_reference_storage_survives_exposing_another_source() {
    let mut vm = vm(
        "#DIM ROOT, 2\n#DIM OTHER, 2\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT, OTHER\nPRINTFORML {ROOT:0},{OTHER:0}\nRETURN\n\
         @RECURSE(ARG, DATA, PLAIN)\n#DIM DYNAMIC BUFFER, 2\n#DIM REF DATA\n#DIM REF PLAIN\nBUFFER:0 = ARG\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER, PLAIN\nELSE\nDATA:0 = 77\nENDIF\nPRINTFORML {BUFFER:0},{PLAIN:0}\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1,0", "77,0", "0,0"])
        }
    );
}

#[test]
fn recursive_string_references_keep_query_and_regex_output_dimensions() {
    let mut vm = vm(
        "#DIMS ROOT, 3\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIMS DYNAMIC BUFFER, 3\n#DIMS REF DATA\n#DIM GROUPCOUNT\n\
         BUFFER:0 = \"b\"\nBUFFER:1 = \"c\"\nIF ARG > 1\nCALL RECURSE, ARG - 1, BUFFER\nELSE\nPRINTVL VARSIZE(\"DATA\")\nPRINTSL REPLACE(\"aa\", \"a\", DATA, 1)\nPRINTVL REGEXPMATCH(\"xy\", \"(.)\", GROUPCOUNT, DATA)\nENDIF\nPRINTSL BUFFER:0\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["3", "bc", "2", "b", "x"])
        }
    );
}

#[test]
fn reference_multi_sort_checks_all_backing_limits_before_mutation() {
    let mut vm = vm("@SYSTEM_TITLE\nCALL OUTER\nRETURN\n\
         @OUTER\n#DIM DYNAMIC KEYS, 3\n#DIM DYNAMIC LIMITED, 4\n\
         KEYS = 3, 1, 2\nCALL SORT, KEYS, LIMITED\nRETURN\n\
         @SORT(KEYS, VALUES)\n#DIM REF KEYS\n#DIM REF VALUES\nARRAYMSORT KEYS, VALUES\nRETURN\n");
    assert!(vm.program.skipped_functions.is_empty());
    let limited = vm
        .program
        .functions
        .iter()
        .find(|function| function.name == "OUTER")
        .unwrap()
        .local_variables
        .iter()
        .copied()
        .find(|variable| vm.program.variable_layouts[*variable as usize].dimensions == [4])
        .unwrap();
    // Simulate the shared dense-storage budget being exhausted for LIMITED.
    std::sync::Arc::make_mut(&mut vm.data.frame_dense_lengths)[limited as usize] = None;
    let VmEvent::Fault { fault } = vm.run(1_000) else {
        panic!("expected array storage fault");
    };
    assert_eq!(fault.code, "E_ARRAYMSORT_VARIABLE");
    let keys = vm.resolve_variable("KEYS").unwrap();
    assert_eq!(
        (0..3)
            .map(|index| vm.get(keys, &[index]).as_int())
            .collect::<Vec<_>>(),
        [3, 1, 2]
    );
}

#[test]
fn mutually_recursive_reference_calls_preserve_dynamic_backing_identity() {
    let mut vm = vm(
        "#DIM ROOT, 1\n@SYSTEM_TITLE\nCALL A, 2, ROOT\nPRINTVL ROOT:0\nRETURN\n\
         @A(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\nBUFFER:0 = ARG\nIF ARG > 1\nCALL B, ARG - 1, BUFFER\nELSE\nDATA:0 = 77\nENDIF\nPRINTVL BUFFER:0\nRETURN\n\
         @B(ARG, DATA)\n#DIM REF DATA\nCALL A, ARG, DATA\nRETURN\n",
    );
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1", "77", "0"])
        }
    );
    assert!(vm.data.reference_storages.is_empty());
}

#[test]
fn tail_recursive_reference_storage_is_released_after_return() {
    let mut vm = vm("#DIM ROOT\n@SYSTEM_TITLE\nCALL RECURSE, 2, ROOT\nRETURN\n\
         @RECURSE(ARG, DATA)\n#DIM DYNAMIC BUFFER, 1\n#DIM REF DATA\nBUFFER:0 = ARG\nIF ARG > 1\nJUMP RECURSE, ARG - 1, BUFFER\nELSE\nDATA:0 = 77\nENDIF\nPRINTVL BUFFER:0\nRETURN\n");
    assert_eq!(
        vm.run(1_000),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"])
        }
    );
    assert!(vm.data.reference_storages.is_empty());
}

#[test]
fn data_table_nocase_preserves_reference_case_conflict_state() {
    let mut vm = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut columns = DataTable::new();
    assert!(columns.add_column("Name".into(), crate::data_table::DataKind::String, true));
    columns.columns.push(crate::data_table::DataColumn {
        name: "name".into(),
        kind: crate::data_table::DataKind::String,
        nullable: true,
        default: None,
        date_time_mode: crate::data_table::DateTimeMode::UnspecifiedLocal,
    });
    vm.data.data_tables.insert("columns".into(), columns);

    let mut unique = DataTable::new();
    assert!(unique.add_column("value".into(), crate::data_table::DataKind::String, true));
    unique
        .add_row(&[(
            "value".into(),
            crate::data_table::DataValue::String("A".into()),
        )])
        .unwrap();
    unique
        .add_row(&[(
            "value".into(),
            crate::data_table::DataValue::String("a".into()),
        )])
        .unwrap();
    unique
        .constraints
        .push(crate::data_table::UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
    vm.data.data_tables.insert("unique".into(), unique);

    let nocase = |vm: &mut Vm, name: &str| {
        vm.eval_data_table_builtin(
            builtin_id::DT_NOCASE,
            &[Value::String(name), Value::Int(1)],
            "DT_NOCASE",
            Span::default(),
        )
    };
    assert_eq!(nocase(&mut vm, "columns"), Some(Ok(Value::Int(1))));
    assert!(!vm.data.data_tables[&brera_core::EraString::from("columns")].case_sensitive);
    assert!(matches!(
        nocase(&mut vm, "unique"),
        Some(Err(VmEvent::Fault { fault })) if fault.code == "E_DT_UNIQUE"
    ));
    let table = &vm.data.data_tables[&brera_core::EraString::from("unique")];
    assert!(!table.case_sensitive);
    assert!(table.has_constraint_conflict());
    let restored = Vm::restore(vm.program.clone(), vm.snapshot()).unwrap();
    let table = &restored.data.data_tables[&brera_core::EraString::from("unique")];
    assert!(!table.case_sensitive);
    assert!(table.has_constraint_conflict());

    vm.data
        .data_tables
        .insert("normal".into(), DataTable::new());
    assert_eq!(nocase(&mut vm, "normal"), Some(Ok(Value::Int(1))));
    assert!(!vm.data.data_tables[&brera_core::EraString::from("normal")].case_sensitive);
}

#[test]
fn data_table_required_column_with_rows_faults_atomically() {
    let mut vm = vm("@SYSTEM_TITLE\n\
         RESULT = DT_CREATE(\"db\")\n\
         RESULT = DT_ROW_ADD(\"db\")\n\
         INPUT\n\
         RESULT = DT_COLUMN_ADD(\"db\", \"required\", \"string\", 0)\n\
         RETURN\n");
    let VmEvent::HostRequest {
        id,
        request: HostRequest::TimePoint,
    } = vm.run(100)
    else {
        panic!("expected row timestamp request");
    };
    vm.resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    let generation = run_to_input(&mut vm);
    let table = vm.data.data_tables[&brera_core::EraString::from("db")].clone();
    vm.resume_input(generation, Value::Int(0)).unwrap();
    let VmEvent::Fault { fault } = vm.run(100) else {
        panic!("expected required column fault");
    };
    assert_eq!(fault.code, "E_DT_NULL");
    assert_eq!(table.columns.len(), 1);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        vm.data.data_tables[&brera_core::EraString::from("db")],
        table
    );
    assert!(Vm::restore(vm.program.clone(), vm.snapshot()).is_ok());
}

#[test]
fn data_table_cell_get_accepts_padded_numeric_strings() {
    let mut vm = vm("@SYSTEM_TITLE\nINPUT\nRETURN\n");
    let mut table = DataTable::new();
    assert!(table.add_column("value".into(), crate::data_table::DataKind::String, true));
    table
        .add_row(&[(
            "value".into(),
            crate::data_table::DataValue::String(" 12 ".into()),
        )])
        .unwrap();
    vm.data.data_tables.insert("db".into(), table);

    assert_eq!(
        vm.eval_data_table_builtin(
            builtin_id::DT_CELL_GET,
            &[Value::String("db"), Value::Int(0), Value::String("value"),],
            "DT_CELL_GET",
            Span::default(),
        ),
        Some(Ok(Value::Int(12)))
    );
}

#[test]
fn array_multi_sort_updates_find_results_and_snapshots() {
    for sort in ["ARRAYMSORT(KEY, VALUES)", "ARRAYMSORTEX(KEY, NAMES, 1, 3)"] {
        let source = format!(
            "#DIM KEY, 3\n#DIM VALUES, 3\n#DIMS NAMES, 2\n@SYSTEM_TITLE\nKEY = 3, 1, 2\nVALUES = 30, 10, 20\nNAMES:0 = \"KEY\"\nNAMES:1 = \"VALUES\"\nPRINTVL FINDELEMENT(KEY, 1, 0, 3)\nPRINTVL FINDELEMENT(VALUES, 10, 0, 3)\nINPUT\nPRINTVL {sort}\nINPUT\nPRINTVL FINDELEMENT(KEY, 1, 0, 3)\nPRINTVL FINDELEMENT(VALUES, 10, 0, 3)\nRETURN\n",
        );
        let mut vm = vm(&source);
        let key = vm.variable_ids["KEY"];
        let values = vm.variable_ids["VALUES"];
        let generation = run_to_input(&mut vm);
        assert!(vm.array_find_cache.contains_key(&key));
        assert!(vm.array_find_cache.contains_key(&values));
        vm.clear_dense_dirty(key);
        vm.clear_dense_dirty(values);

        vm.resume_input(generation, Value::Int(0)).unwrap();
        let generation = run_to_input(&mut vm);
        for variable in [key, values] {
            assert_eq!(vm.data.dense_dirty[variable as usize], Some(vec![true; 3]));
            let mut dirty_indices = vm.data.dense_dirty_indices[variable as usize]
                .clone()
                .unwrap();
            dirty_indices.sort_unstable();
            assert_eq!(dirty_indices, [0, 1, 2]);
        }

        let bytes = rmp_serde::to_vec_named(&vm.snapshot_view()).unwrap();
        let saved = rmp_serde::from_slice(&bytes).unwrap();
        let mut restored = Vm::restore(vm.program.clone(), saved).unwrap();
        for runtime in [&mut vm, &mut restored] {
            runtime.resume_input(generation, Value::Int(0)).unwrap();
            let VmEvent::OutputBatch { ops } = runtime.run(100) else {
                panic!("expected sorted search output from {sort}");
            };
            assert_eq!(output_text(&ops), "0\n0", "{sort}");
            assert!(matches!(runtime.run(100), VmEvent::Halt { .. }));
        }
    }
}

#[test]
fn array_multi_sort_materializes_untouched_eligible_arrays() {
    let mut vm =
        vm("#DIM KEY, 3\n#DIM VALUES, 3\n@SYSTEM_TITLE\nPRINTVL ARRAYMSORT(KEY, VALUES)\nRETURN\n");
    let key = vm.variable_ids["KEY"] as usize;
    let values = vm.variable_ids["VALUES"] as usize;
    assert!(vm.data.dense_variables[key].is_none());
    assert!(vm.data.dense_variables[values].is_none());
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"]),
        }
    );
    assert_eq!(vm.data.dense_variables[key].as_ref().map(Vec::len), Some(3));
    assert_eq!(
        vm.data.dense_variables[values].as_ref().map(Vec::len),
        Some(3)
    );
}

#[test]
fn array_multi_sort_ex_materializes_untouched_eligible_arrays() {
    let mut vm = vm(
        "#DIM KEY, 3\n#DIMS NAMES, 1\n@SYSTEM_TITLE\nNAMES:0 = \"KEY\"\nPRINTVL ARRAYMSORTEX(KEY, NAMES, 1, 3)\nRETURN\n",
    );
    let key = vm.variable_ids["KEY"] as usize;
    let names = vm.variable_ids["NAMES"] as usize;
    assert!(vm.data.dense_variables[key].is_none());
    assert!(vm.data.dense_variables[names].is_none());
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["1"]),
        }
    );
    assert_eq!(vm.data.dense_variables[key].as_ref().map(Vec::len), Some(3));
    assert_eq!(
        vm.data.dense_variables[names].as_ref().map(Vec::len),
        Some(1)
    );
}

#[test]
fn resolves_hotkeys_against_the_live_state_array() {
    let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![
                ProgramSource {
                    path: "ERB/TEST.ERB".into(),
                    text: "@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(2)\nRESULT = HOTKEY_STATE(0, 1)\nRESULT = HOTKEY_STATE(1, 405)\nRETURN\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "HOTKEY.ERB".into(),
                    text: "@HOTKEY(KEY)\nIF STATE:0 == 1\n SIF KEY == KEYS:G\n  RETURN STATE:1\nENDIF\nRETURN -1\n".into(),
                    layer: 0,
                },
            ],
            ..ProgramBundle::default()
        })
        .unwrap();
    let mut vm = Vm::new(program);
    assert_eq!(vm.resolve_hotkey(i32::from(b'G')).unwrap(), None);
    assert_eq!(vm.run(100), VmEvent::Halt { result: 0 });
    assert_eq!(vm.resolve_hotkey(i32::from(b'G')).unwrap(), Some(405));
    assert_eq!(vm.resolve_hotkey(i32::from(b'A')).unwrap(), Some(-1));
}

#[test]
fn executes_array_and_unquoted_string_assignments() {
    let mut vm = vm(
        "#DIM VALUES, 5\n#DIMS LABEL\n@SYSTEM_TITLE\nVALUES = 5, 6, 7\nLABEL = sample label\nPRINTFORML {VALUES:0}/{VALUES:1}/{VALUES:2} %LABEL%\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "5/6/7 sample label".into()
                },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn call_frames_isolate_local_arrays() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nLOCAL:0 = 9\nCALL INNER\nPRINTVL LOCAL:0\nRETURN\n@INNER\nPRINTVL LOCAL:0\nLOCAL:0 = 5\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text { text: "0".into() },
                OutputOp::Newline,
                OutputOp::Text { text: "9".into() },
                OutputOp::Newline,
            ]
        }
    );
}

#[test]
fn rejects_const_writes_and_dense_array_overflow() {
    let mut constant = vm("#DIM CONST VALUE = 3\n@SYSTEM_TITLE\nVALUE = 4\nRETURN\n");
    assert!(matches!(
        constant.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_CONST_WRITE"
    ));

    let mut overflow = vm("#DIM VALUES, 2\n@SYSTEM_TITLE\nVALUES:2 = 1\nRETURN\n");
    let VmEvent::Fault { fault } = overflow.run(100) else {
        panic!("expected array overflow fault");
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
    assert_eq!(fault.variable.as_deref(), Some("VALUES"));
    assert_eq!(fault.indices.as_ref(), [2]);
}

#[test]
fn validates_ordinary_array_read_indices() {
    let mut boundary =
        vm("#DIM VALUES, 2\n@SYSTEM_TITLE\nVALUES:1 = 7\nPRINTVL VALUES:1\nRETURN\n");
    assert_eq!(
        boundary.run(100),
        VmEvent::OutputBatch {
            ops: text_lines(&["7"])
        }
    );

    for source in [
        "#DIM VALUES, 2\n@SYSTEM_TITLE\nPRINTVL VALUES:2\nRETURN\n",
        "#DIM VALUES, 2\n@SYSTEM_TITLE\nPRINTVL VALUES:(0 - 1)\nRETURN\n",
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

#[test]
fn large_arrays_use_bounded_sparse_storage_without_losing_range_checks() {
    let mut runtime = vm(
        "#DIM FIRST, 1000000\n#DIM SECOND, 1000000\n#DIM VALUES, 1000000\n@SYSTEM_TITLE\nVALUES:999999 = 7\nPRINTVL VALUES:999999\nRETURN\n",
    );
    let variable = runtime.variable_ids["VALUES"] as usize;
    assert!(runtime.data.dense_variables[variable].is_none());
    let VmEvent::OutputBatch { ops } = runtime.run(100) else {
        panic!("expected sparse array output");
    };
    assert_eq!(output_text(&ops), "7");

    let mut overflow = vm("#DIM VALUES, 1000000\n@SYSTEM_TITLE\nVALUES:1000000 = 1\nRETURN\n");
    let VmEvent::Fault { fault } = overflow.run(100) else {
        panic!("expected sparse array overflow fault");
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
    assert_eq!(fault.variable.as_deref(), Some("VALUES"));
    assert_eq!(fault.indices.as_ref(), [1_000_000]);
}

#[test]
fn bounds_dynamic_and_regex_runtime_caches() {
    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    assert_eq!(
        vm.compile_dynamic_expression(&"A".repeat(64 * 1024 + 1), Span::default())
            .unwrap_err()
            .code,
        "E_DYNAMIC_CACHE_LIMIT"
    );
    assert_eq!(
        vm.compile_dynamic_form(&"A".repeat(64 * 1024 + 1), Span::default())
            .unwrap_err()
            .code,
        "E_DYNAMIC_CACHE_LIMIT"
    );
    let retained = vm
        .compile_dynamic_form("retained", Span::default())
        .unwrap();
    for index in 0..=4_096 {
        vm.compile_dynamic_expression(&index.to_string(), Span::default())
            .expect("dynamic expression remains available after cache eviction");
        vm.compile_dynamic_form(&format!("form-{index}"), Span::default())
            .expect("dynamic form remains available after cache eviction");
    }
    assert_eq!(vm.dynamic_expressions.len(), 4_096);
    assert_eq!(vm.dynamic_forms.len(), 4_096);
    assert_eq!(
        vm.eval_non_suspending(retained, Span::default(), "retained form")
            .unwrap(),
        Value::String("retained")
    );
    assert_eq!(
        vm.evaluate_expression("STRFORM(\"form-0\")").unwrap(),
        Value::String("form-0")
    );
    for index in 0..4_096 {
        vm.regex_cache.insert(
            format!("cached-{index}"),
            brera_core::compile_regex_utf16(&"a".into()).expect("valid regex"),
        );
    }
    vm.cached_regex("REGEXPMATCH", "b", "E_BUILTIN_REGEX", Span::default())
        .expect("regex remains available after cache eviction");
    assert_eq!(vm.regex_cache.len(), 4_096);
    assert_eq!(
        vm.evaluate_expression("REGEXPMATCH(\"b\", \"b\")").unwrap(),
        Value::Int(1)
    );
}

#[test]
fn regex_match_counts_all_matches_but_retains_only_output_capacity() {
    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    let capacity =
        vm.program.variable_layouts[vm.variable_ids["RESULTS"] as usize].dimensions[0] as usize;
    let result = vm
        .prepare_regex_match(
            &"a".repeat(capacity * 4).into(),
            &"(a)".into(),
            true,
            None,
            None,
            Span::default(),
        )
        .expect("regex match");
    assert_eq!(result.count, (capacity * 4) as i64);
    assert_eq!(result.values.len(), capacity);
}

#[test]
fn bounds_string_repeat_results_and_encodes_unicode_in_one_pass() {
    let repeated = "a".repeat(2_000);
    let mut repeated_vm = vm(&format!(
        "@SYSTEM_TITLE\nPRINTSL \"{repeated}\" * 9999\nRETURN\n"
    ));
    assert!(matches!(
        repeated_vm.run(100),
        VmEvent::Fault {
            fault: RuntimeFault { code, .. }
        } if code == "E_STRING_REPEAT"
    ));

    let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
    let text = "a".repeat(900);
    vm.encode_unicode_command(&text, Span::default())
        .expect("encode unicode");
    let result = vm.variable_ids["RESULT"];
    assert_eq!(vm.get(result, &[0]), &Value::Int(900));
    assert_eq!(vm.get(result, &[900]), &Value::Int(i64::from(b'a')));
}

#[test]
fn game_save_load_resets_values_and_copies_array_intersections() {
    let source = "#DIM SAVEDATA CUSTOM_SAVE, 2, 3\n\
                      @SYSTEM_TITLE\n\
                      CUSTOM_SAVE:0:0 = 0\n\
                      CFLAG:0:0 = 0\n\
                      PRINTV GAMEBASE_GAMECODE\n\
                      PRINTV GAMEBASE_VERSION\n\
                      PRINTV GAMEBASE_ALLOWVERSION\n\
                      PRINTV LASTLOAD_NO\n\
                      PRINTS LASTLOAD_TEXT\n\
                      RETURN\n";
    let mut original = vm(source);
    for (name, value) in [
        ("GAMEBASE_GAMECODE", 77),
        ("GAMEBASE_VERSION", 1234),
        ("GAMEBASE_ALLOWVERSION", 1000),
    ] {
        let variable = original.variable_ids[name];
        original.set_internal(variable, Vec::new(), Value::Int(value));
    }
    let custom = original.variable_ids["CUSTOM_SAVE"];
    original.set_internal(custom, vec![1, 2], Value::Int(42));
    original.data.character_count = 1;
    let cflag = original.variable_ids["CFLAG"];
    original.set_internal(cflag, vec![0, 1], Value::Int(9));
    let mut document = original.save_document("loaded".into()).unwrap();
    let custom_entry = document
        .variables
        .iter_mut()
        .find(|entry| entry.key == "CUSTOM_SAVE")
        .unwrap();
    custom_entry.value = SavePayload::IntArray {
        dimensions: vec![3, 2],
        values: vec![1, 2, 3, 4, 5, 6],
    };

    let mut restored = vm(source);
    for (name, value) in [
        ("GAMEBASE_GAMECODE", 77),
        ("GAMEBASE_VERSION", 1234),
        ("GAMEBASE_ALLOWVERSION", 1000),
    ] {
        let variable = restored.variable_ids[name];
        restored.set_internal(variable, Vec::new(), Value::Int(value));
    }
    let restored_custom = restored.variable_ids["CUSTOM_SAVE"];
    restored.set_internal(restored_custom, vec![0, 2], Value::Int(99));
    restored.load_document(7, &document).unwrap();

    let custom_id = restored.variable_ids["CUSTOM_SAVE"];
    assert_eq!(restored.get(custom_id, &[0, 0]), &Value::Int(1));
    assert_eq!(restored.get(custom_id, &[0, 1]), &Value::Int(2));
    assert_eq!(restored.get(custom_id, &[0, 2]), &Value::Int(0));
    assert_eq!(restored.get(custom_id, &[1, 0]), &Value::Int(3));
    assert_eq!(restored.get(custom_id, &[1, 1]), &Value::Int(4));
    assert_eq!(restored.get(custom_id, &[1, 2]), &Value::Int(0));
    assert_eq!(restored.data.character_count, 1);
    assert_eq!(restored.get(cflag, &[0, 1]), &Value::Int(9));
    assert_eq!(
        restored.get(restored.variable_ids["LASTLOAD_NO"], &[]),
        &Value::Int(7)
    );
    assert_eq!(
        restored.get(restored.variable_ids["LASTLOAD_TEXT"], &[]),
        &Value::String("loaded")
    );
}

#[test]
fn large_sparse_save_arrays_round_trip_without_dense_materialization() {
    let source = "#DIM FILLER_A, 1, 1000000\n#DIM FILLER_B, 1, 1000000\n#DIM SAVEDATA BIG, 1, 1000000\n@SYSTEM_TITLE\nRETURN\n";
    let mut original = vm(source);
    let variable = original.variable_ids["BIG"];
    std::sync::Arc::make_mut(&mut original.program).variable_layouts[variable as usize]
        .default_int = 7;
    original.data.dense_variables[variable as usize] = None;
    original.set_internal(variable, vec![0, 123_456], Value::Int(7));
    original.set_internal(variable, vec![0, 123_457], Value::Int(0));
    original.set_internal(variable, vec![0, 999_999], Value::Int(73));
    original
        .data
        .indexed_variables
        .insert(variable, vec![0, 123_456], Value::Int(7));

    let document = original.save_document("large".into()).unwrap();
    assert!(matches!(
        document.variables.iter().find(|entry| entry.key == "BIG").map(|entry| &entry.value),
        Some(SavePayload::SparseIntArray { dimensions, default, values, .. })
            if dimensions == &vec![1, 1_000_000]
                && *default == 7
                && values == &vec![(123_457, 0), (999_999, 73)]
    ));

    let mut restored = vm(source);
    let restored_variable = restored.variable_ids["BIG"];
    std::sync::Arc::make_mut(&mut restored.program).variable_layouts[restored_variable as usize]
        .default_int = 7;
    restored.data.dense_variables[restored_variable as usize] = None;
    restored.load_document(0, &document).unwrap();
    assert_eq!(
        restored.get(restored_variable, &[0, 999_999]),
        &Value::Int(73)
    );
    assert_eq!(
        restored.get(restored_variable, &[0, 123_457]),
        &Value::Int(0)
    );
    assert_eq!(
        restored.get(restored_variable, &[0, 123_456]),
        &Value::Int(7)
    );
    assert_eq!(restored.get(restored_variable, &[0, 0]), &Value::Int(7));
}

#[test]
fn game_save_load_resets_static_private_arrays() {
    let source = "@SYSTEM_TITLE\n\
                  CALL POPULATE\n\
                  RETURN\n\
                  @POPULATE\n\
                  #DIMS NAMES, 3\n\
                  NAMES:1 = \"cached\"\n\
                  RETURN\n";
    let mut vm = vm(source);
    assert!(matches!(vm.run(1_000), VmEvent::Halt { .. }));
    let names = vm
        .program
        .variables
        .iter()
        .position(|name| name.starts_with("__BRERA_LOCAL_") && name.ends_with("_NAMES"))
        .expect("private NAMES variable") as u32;
    assert_eq!(vm.get(names, &[1]).as_string(), "cached");

    let document = vm.save_document("slot".into()).unwrap();
    vm.load_document(0, &document).unwrap();

    assert_eq!(vm.get(names, &[1]).as_string(), "");
}
