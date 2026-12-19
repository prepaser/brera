use super::*;
use brera_core::EraString;

#[test]
fn data_table_cell_set_uses_value_argument_with_index_and_id_selectors() {
    use crate::data_table::DataKind;

    for restore in [false, true] {
        let mut runtime = vm(
            "@SYSTEM_TITLE\nPRINTVL DT_CELL_SET(\"db\",0,\"v\",11)\nPRINTVL DT_CELL_SET(\"db\",1,\"v\",22,0)\nPRINTVL DT_CELL_SET(\"db\",1,\"s\",\"ok\",1)\nPRINTVL DT_CELL_SET(\"db\",2,\"v\",44,1)\nPRINTVL DT_CELL_GET(\"db\",0,\"v\")\nPRINTVL DT_CELL_GET(\"db\",1,\"v\")\nPRINTSL DT_CELL_GETS(\"db\",0,\"s\")\nRETURN\n",
        );
        let mut table = DataTable::new();
        assert!(table.add_column("v".into(), DataKind::Int64, true));
        assert!(table.add_column("s".into(), DataKind::String, true));
        table.add_row(&[]).unwrap();
        table.add_row(&[]).unwrap();
        runtime.data.data_tables.insert("db".into(), table);
        let mut output = Vec::new();
        loop {
            match runtime.run(1) {
                VmEvent::Yield => {}
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
            if restore {
                runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
            }
        }
        assert_eq!(output_text(&output), "1\n1\n1\n1\n11\n44\nok");
    }
}

#[test]
fn data_table_row_capture_survives_removal_reuse_and_host_waits() {
    use crate::data_table::{DataKind, DataValue};

    for operation in [
        "DT_CELL_SET(\"db\", 0, \"v\", MUTATE())",
        "DT_ROW_SET(\"db\", 1, \"v\", MUTATE())",
    ] {
        for (removal, expected_other) in [
            ("RESULT=DT_ROW_REMOVE(\"db\",1)", 20),
            ("IDS:0=1\nRESULT=DT_ROW_REMOVE(\"db\",IDS,1)", 20),
            ("RESULT=DT_CLEAR(\"db\")", 0),
        ] {
            let source = format!(
                "#DIM IDS,1\n@SYSTEM_TITLE\nPRINTVL {operation}\nPRINTVL DT_CELL_GET(\"db\",1,\"v\",1)\nPRINTVL DT_CELL_GET(\"db\",2,\"v\",1)\nRETURN\n@MUTATE\n#FUNCTION\n{removal}\nRESULT=DT_ROW_ADD(\"db\",\"v\",99)\nRESULT=GETTIME()\nRETURNF 42\n"
            );
            let mut runtime = vm(&source);
            let mut table = DataTable::new();
            assert!(table.add_column("v".into(), DataKind::Int64, true));
            table.add_row(&[("v".into(), DataValue::Int(10))]).unwrap();
            table.add_row(&[("v".into(), DataValue::Int(20))]).unwrap();
            runtime.data.data_tables.insert("db".into(), table);
            let mut output = Vec::new();
            let mut waits = 0;
            loop {
                match runtime.run(100) {
                    VmEvent::Yield => {}
                    VmEvent::OutputBatch { ops } => output.extend(ops),
                    VmEvent::HostRequest { id, request } => {
                        assert!(!runtime.data_table_row_captures.is_empty());
                        let snapshot = runtime.snapshot();
                        if waits == 0 {
                            let mut wrong_id = snapshot.clone();
                            wrong_id
                                .data_table_row_captures
                                .values_mut()
                                .next()
                                .unwrap()
                                .detached
                                .as_mut()
                                .unwrap()
                                .values[0] = Some(DataValue::Int(999));
                            assert!(Vm::restore(runtime.program.clone(), wrong_id).is_err());

                            let mut missing = snapshot.clone();
                            missing.data_table_row_captures.clear();
                            assert!(Vm::restore(runtime.program.clone(), missing).is_err());
                        }
                        if matches!(request, HostRequest::Clock) {
                            let mut failed =
                                Vm::restore(runtime.program.clone(), snapshot.clone()).unwrap();
                            assert!(
                                failed
                                    .resume_host(
                                        id,
                                        HostResponse::Error {
                                            message: "clock unavailable".into(),
                                        }
                                    )
                                    .is_err()
                            );
                            assert!(failed.data_table_row_captures.is_empty());
                            assert_eq!(failed.next_data_table_row_capture, 0);
                        }
                        runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
                        let response = match request {
                            HostRequest::TimePoint => HostResponse::Integer { value: 1 },
                            HostRequest::Clock => HostResponse::Clock {
                                packed: 20300102030405,
                                text: "2030/01/02 03:04:05".into(),
                                milliseconds: 0,
                            },
                            request => panic!("unexpected request: {request:?}"),
                        };
                        runtime.resume_host(id, response).unwrap();
                        waits += 1;
                    }
                    VmEvent::Halt { .. } => break,
                    event => panic!("unexpected event: {event:?}"),
                }
            }
            assert_eq!(waits, 2);
            assert_eq!(output_text(&output), format!("1\n99\n{expected_other}"));
            assert!(runtime.data_table_row_captures.is_empty());
        }
    }
}

#[test]
fn data_table_row_capture_tracks_detached_schema_changes() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTVL DT_CELL_SET(\"db\",0,\"v\",MUTATE())\nPRINTVL DT_CELL_GET(\"db\",2,\"v\",1)\nRETURN\n@MUTATE\n#FUNCTION\nRESULT=DT_ROW_REMOVE(\"db\",1)\nRESULT=DT_COLUMN_REMOVE(\"db\",\"v\")\nRESULT=DT_COLUMN_ADD(\"db\",\"v\",\"int64\")\nRESULT=GETTIME()\nRETURNF 42\n",
    );
    let mut table = DataTable::new();
    assert!(table.add_column("v".into(), DataKind::Int64, true));
    table.add_row(&[("v".into(), DataValue::Int(10))]).unwrap();
    table.add_row(&[("v".into(), DataValue::Int(20))]).unwrap();
    runtime.data.data_tables.insert("db".into(), table);
    let mut output = Vec::new();
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                runtime
                    .resume_host(
                        id,
                        HostResponse::Clock {
                            packed: 20300102030405,
                            text: "2030/01/02 03:04:05".into(),
                            milliseconds: 0,
                        },
                    )
                    .unwrap();
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "1\n0");
    assert!(runtime.data_table_row_captures.is_empty());
}

#[test]
fn data_table_guards_skip_unused_operands() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm(
        "#DIM HITS\n@SYSTEM_TITLE\nPRINTVL DT_CELL_SET(\"db\",0,\"missing\",TOUCH())\nPRINTVL HITS\nPRINTVL DT_CELL_SET(\"db\",0,\"id\",TOUCH())\nPRINTVL HITS\nPRINTVL DT_CELL_SET(\"db\",999,\"v\",TOUCH())\nPRINTVL HITS\nPRINTVL DT_COLUMN_ADD(\"db\",\"v\",BAD_TYPE())\nPRINTVL HITS\nPRINTVL DT_CELL_SET(\"db\",0,\"v\",TOUCH())\nPRINTVL HITS\nRETURN\n@TOUCH\n#FUNCTION\nHITS+=1\nRETURNF 42\n@BAD_TYPE\n#FUNCTIONS\nHITS+=10\nRETURNF \"invalid\"\n",
    );
    let mut table = DataTable::new();
    assert!(table.add_column("v".into(), DataKind::Int64, true));
    table.add_row(&[("v".into(), DataValue::Int(10))]).unwrap();
    runtime.data.data_tables.insert("db".into(), table);
    let mut output = Vec::new();
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "-3\n0\n0\n0\n-3\n0\n0\n0\n1\n1");
}

#[test]
fn invalid_xml_schema_skips_the_data_operand() {
    let mut runtime = vm(
        "#DIM HITS\n@SYSTEM_TITLE\nPRINTVL DT_FROMXML(\"db\", \"<broken\", DATA())\nPRINTVL HITS\nRETURN\n@DATA\n#FUNCTIONS\nHITS += 1\nRETURNF \"<DocumentElement/>\"\n",
    );
    let mut output = Vec::new();
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "0\n0");
}

#[test]
fn schema_preflight_preserves_data_operand_for_reference_valid_schemas() {
    let (mut schema, _) = crate::data_table_xml::to_xml("db", &DataTable::new()).unwrap();
    let start = schema.find("    <xs:unique").unwrap();
    let end = start + schema[start..].find("</xs:unique>").unwrap() + "</xs:unique>".len();
    schema.replace_range(start..end, "");
    let nullable = schema.replace("type=\"xs:long\"", "type=\"xs:long\" minOccurs=\"0\"");
    let string = schema.replace("type=\"xs:long\"", "type=\"xs:string\"");
    let unsupported = schema.replace("type=\"xs:long\"", "type=\"xs:date\"");
    let invalid = schema.replace("type=\"xs:long\"", "type=\"xs:unknown\"");
    let unbound = schema.replace("type=\"xs:long\"", "type=\"missing:long\"");
    let other = schema.replace("db", "other");
    for (schema, expected) in [
        (nullable, "0\n1"),
        (string, "0\n1"),
        (unsupported, "0\n1"),
        (invalid, "0\n0"),
        (unbound, "0\n0"),
        (other, "0\n0"),
    ] {
        let mut runtime = vm(
            "#DIMS SCHEMA\n#DIM HITS\n@SYSTEM_TITLE\nPRINTVL DT_FROMXML(\"db\", SCHEMA, DATA())\nPRINTVL HITS\nRETURN\n@DATA\n#FUNCTIONS\nHITS += 1\nRETURNF \"<DocumentElement/>\"\n",
        );
        let variable = runtime.resolve_variable("SCHEMA").unwrap();
        runtime.set_internal(variable, Vec::new(), Value::String(schema));
        let mut output = Vec::new();
        loop {
            match runtime.run(100) {
                VmEvent::Yield => {}
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert_eq!(output_text(&output), expected);
    }
}

#[test]
fn invalid_column_type_is_reported_before_nullable_operand() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=DT_CREATE(\"db\")\nPRINTVL DT_COLUMN_ADD(\"db\", \"col\", \"invalid\", STRLENS(GETLINESTR(\"-\")))\nRETURN\n",
    );
    loop {
        match runtime.run(100) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
            VmEvent::Fault { fault } => {
                assert_eq!(fault.code, "E_DT_TYPE");
                break;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
}

#[test]
fn invalid_rgb_component_is_reported_before_later_operands() {
    for expression in [
        "COLOR_FROMRGB(256,STRLENS(GETLINESTR(\"-\")),0)",
        "COLOR_FROMRGB(1,256,STRLENS(GETLINESTR(\"-\")))",
    ] {
        let mut runtime = vm(&format!("@SYSTEM_TITLE\nPRINTVL {expression}\nRETURN\n"));
        loop {
            match runtime.run(100) {
                VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                VmEvent::Fault { fault } => {
                    assert_eq!(fault.code, "E_BUILTIN_RANGE");
                    break;
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }
}

#[test]
fn point_select_cache_tracks_row_removal_and_append() {
    let mut runtime = vm(
        "#DIM IDS,1\n@SYSTEM_TITLE\nRESULT=DT_CREATE(\"db\")\nRESULT=DT_ROW_ADD(\"db\")\nRESULT=DT_ROW_ADD(\"db\")\nPRINTVL DT_SELECT(\"db\",\"id = 2\",,IDS)\nPRINTVL IDS:0\nRESULT=DT_ROW_REMOVE(\"db\",1)\nPRINTVL DT_SELECT(\"db\",\"id = 2\",,IDS)\nPRINTVL IDS:0\nRESULT=DT_ROW_ADD(\"db\")\nPRINTVL DT_SELECT(\"db\",\"id = 3\",,IDS)\nPRINTVL IDS:0\nRETURN\n",
    );
    let mut output = Vec::new();
    let mut next_id = 1;
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                runtime
                    .resume_host(id, HostResponse::Integer { value: next_id })
                    .unwrap();
                next_id += 1;
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "1\n2\n1\n2\n1\n3");
}

#[test]
fn ordinary_point_select_cache_tracks_mutations_and_sort_order() {
    let mut runtime = vm(
        "#DIM IDS,8\n@SYSTEM_TITLE\nRESULT=DT_CREATE(\"db\")\nRESULT=DT_COLUMN_ADD(\"db\",\"x\",\"int64\")\nRESULT=DT_COLUMN_ADD(\"db\",\"sort\",\"int64\")\nRESULT=DT_ROW_ADD(\"db\",\"x\",7,\"sort\",2)\nRESULT=DT_ROW_ADD(\"db\",\"x\",7,\"sort\",1)\nPRINTVL DT_SELECT(\"db\",\"x = 7\",\"sort ASC\",IDS)\nPRINTVL IDS:0\nPRINTVL IDS:1\nRESULT=DT_CELL_SET(\"db\",1,\"x\",8,1)\nPRINTVL DT_SELECT(\"db\",\"x = 7\",\"sort ASC\",IDS)\nPRINTVL IDS:0\nRESULT=DT_ROW_REMOVE(\"db\",2)\nPRINTVL DT_SELECT(\"db\",\"x = 7\",\"sort ASC\",IDS)\nRESULT=DT_ROW_ADD(\"db\",\"x\",7,\"sort\",3)\nPRINTVL DT_SELECT(\"db\",\"x = 7\",\"sort ASC\",IDS)\nPRINTVL IDS:0\nRETURN\n",
    );
    let mut output = Vec::new();
    let mut next_id = 1;
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                runtime
                    .resume_host(id, HostResponse::Integer { value: next_id })
                    .unwrap();
                next_id += 1;
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "2\n2\n1\n1\n2\n0\n1\n3");
}

#[test]
fn string_point_select_cache_tracks_cell_and_collation_changes() {
    let mut runtime = vm(
        "#DIM IDS,8\n@SYSTEM_TITLE\nRESULT=DT_CREATE(\"db\")\nRESULT=DT_COLUMN_ADD(\"db\",\"name\",\"string\")\nRESULT=DT_ROW_ADD(\"db\",\"name\",\"A \")\nRESULT=DT_ROW_ADD(\"db\",\"name\",\"a\")\nRESULT=DT_NOCASE(\"db\",1)\nPRINTVL DT_SELECT(\"db\",\"name = 'a'\",\"id ASC\",IDS)\nPRINTVL IDS:0\nPRINTVL IDS:1\nRESULT=DT_CELL_SET(\"db\",1,\"name\",\"b\",1)\nPRINTVL DT_SELECT(\"db\",\"name = 'a'\",\"id ASC\",IDS)\nPRINTVL IDS:0\nRESULT=DT_NOCASE(\"db\",0)\nPRINTVL DT_SELECT(\"db\",\"name = 'A'\",\"id ASC\",IDS)\nRETURN\n",
    );
    let mut output = Vec::new();
    let mut next_id = 1;
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                runtime
                    .resume_host(id, HostResponse::Integer { value: next_id })
                    .unwrap();
                next_id += 1;
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(output_text(&output), "2\n1\n2\n1\n2\n0");
}

#[test]
fn captured_cell_uses_the_current_column_conversion_after_reentrancy() {
    use crate::data_table::{DataKind, DataValue};

    for (initial, new_kind, function, result) in [
        (DataValue::Int(1), "string", "#FUNCTION", "42"),
        (
            DataValue::String("1".into()),
            "int64",
            "#FUNCTIONS",
            "\"42\"",
        ),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nPRINTVL DT_CELL_SET(\"db\",0,\"v\",MUTATE())\nPRINTSL DT_CELL_GETS(\"db\",0,\"v\")\nRETURN\n@MUTATE\n{function}\nRESULT=DT_COLUMN_REMOVE(\"db\",\"v\")\nRESULT=DT_COLUMN_ADD(\"db\",\"v\",\"{new_kind}\")\nRETURNF {result}\n"
        );
        let mut runtime = vm(&source);
        let mut table = DataTable::new();
        let initial_kind = match &initial {
            DataValue::Int(_) => DataKind::Int64,
            _ => DataKind::String,
        };
        assert!(table.add_column("v".into(), initial_kind, true));
        table.add_row(&[("v".into(), initial)]).unwrap();
        runtime.data.data_tables.insert("db".into(), table);
        let mut output = Vec::new();
        loop {
            match runtime.run(100) {
                VmEvent::Yield => {}
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert_eq!(output_text(&output), "1\n42");
    }
}

#[test]
fn unique_table_conflicts_survive_game_and_global_loads() {
    use crate::data_table::{DataKind, DataValue, UniqueConstraint};

    let mut table = DataTable::new();
    assert!(table.add_column("name".into(), DataKind::String, true));
    table.constraints.push(UniqueConstraint {
        columns: vec![1],
        primary_key: false,
    });
    table
        .add_row(&[("name".into(), DataValue::String("a".into()))])
        .unwrap();
    table
        .add_row(&[("name".into(), DataValue::String("b".into()))])
        .unwrap();
    table.rows[1].values[1] = Some(DataValue::String("a ".into()));
    let (schema, data) = crate::data_table_xml::to_xml("db", &table).unwrap();
    assert!(crate::data_table_xml::from_xml("db", &schema, &data).is_err());
    let entry = SaveEntry {
        key: "db".into(),
        value: SavePayload::DataTable { schema, data },
    };

    let mut game = vm_with_extended(
        "@SYSTEM_TITLE\nRETURN\n",
        ExtendedDataConfig {
            save_data_tables: vec!["db".into()],
            ..ExtendedDataConfig::default()
        },
    );
    let mut save = game.save_document(String::new()).unwrap();
    save.variables.push(entry.clone());
    game.load_document(0, &save).unwrap();
    assert!(game.data.data_tables[&EraString::from("db")].has_constraint_conflict());
    assert!(Vm::restore(game.program.clone(), game.snapshot()).is_ok());

    let mut global = vm_with_extended(
        "@SYSTEM_TITLE\nRETURN\n",
        ExtendedDataConfig {
            global_data_tables: vec!["db".into()],
            ..ExtendedDataConfig::default()
        },
    );
    global
        .validate_extended_entries(
            std::slice::from_ref(&entry),
            super::super::persistence::ExtendedSaveScope::Global,
        )
        .unwrap();
    global
        .validate_global_entries(std::slice::from_ref(&entry))
        .unwrap();
    global.load_global_entry(&entry).unwrap();
    assert!(global.data.data_tables[&EraString::from("db")].has_constraint_conflict());

    let id = table.rows[0].values[0].clone();
    table.rows[1].values[0] = id;
    let (schema, data) = crate::data_table_xml::to_xml("db", &table).unwrap();
    let invalid = SaveEntry {
        key: "db".into(),
        value: SavePayload::DataTable { schema, data },
    };
    let mut invalid_save = game.save_document(String::new()).unwrap();
    invalid_save.variables.retain(|entry| entry.key != "db");
    invalid_save.variables.push(invalid.clone());
    assert!(game.load_document(0, &invalid_save).is_err());
    assert!(
        global
            .validate_extended_entries(
                std::slice::from_ref(&invalid),
                super::super::persistence::ExtendedSaveScope::Global
            )
            .is_err()
    );
    assert!(global.load_global_entry(&invalid).is_err());

    let invalid_schema = SaveEntry {
        key: "db".into(),
        value: SavePayload::DataTable {
            schema: "<invalid".into(),
            data: "<DocumentElement />".into(),
        },
    };
    assert!(
        global
            .validate_extended_entries(
                std::slice::from_ref(&invalid_schema),
                super::super::persistence::ExtendedSaveScope::Global
            )
            .is_err()
    );
    assert!(global.load_global_entry(&invalid_schema).is_err());
}

#[test]
fn data_table_array_row_set_checks_each_pair() {
    use crate::data_table::{DataKind, DataValue, UniqueConstraint};

    for (first, second, expected, should_fault) in
        [(1, 2, 0, true), (2, 1, 2, true), (2, 3, 3, false)]
    {
        let mut runtime = vm(&format!(
            "#DIMS COLUMNS, 2\n#DIM VALUES, 2\n@SYSTEM_TITLE\nCOLUMNS:0 = \"v\"\nCOLUMNS:1 = \"v\"\nVALUES:0 = {first}\nVALUES:1 = {second}\nRESULT = DT_ROW_SET(\"db\", 1, COLUMNS, VALUES, 2)\nRETURN\n"
        ));
        let mut table = DataTable::new();
        assert!(table.add_column("v".into(), DataKind::Int64, true));
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        table.add_row(&[("v".into(), DataValue::Int(0))]).unwrap();
        table.add_row(&[("v".into(), DataValue::Int(1))]).unwrap();
        runtime.data.data_tables.insert("db".into(), table);
        loop {
            match runtime.run(100) {
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                VmEvent::Fault { fault } => {
                    assert!(should_fault);
                    assert_eq!(fault.code, "E_DT_UNIQUE");
                    break;
                }
                VmEvent::Halt { .. } if !should_fault => break,
                event => panic!("expected unique constraint fault, got {event:?}"),
            }
        }
        assert_eq!(
            runtime.data.data_tables[&EraString::from("db")].cell(1, "v", true),
            Some(&Some(DataValue::Int(expected)))
        );
    }
}

#[test]
fn data_table_row_add_reserves_id_before_nested_values_and_restores() {
    let mut runtime = vm(
        "#DIM CHILD\n#DIM OUTER\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_COLUMN_ADD(\"db\", \"v\", \"int64\")\nOUTER = DT_ROW_ADD(\"db\", \"v\", ADD_CHILD())\nPRINTFORML {OUTER},{CHILD}\nPRINTVL DT_CELL_GET(\"db\", 0, \"v\")\nPRINTVL DT_CELL_GET(\"db\", 1, \"v\")\nRETURN\n@ADD_CHILD()\n#FUNCTION\nCHILD = DT_ROW_ADD(\"db\", \"v\", 10)\nRETURNF 42\n",
    );
    let mut stamp = 0;
    let mut output = Vec::new();
    loop {
        match runtime.run(100) {
            VmEvent::Yield => {}
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => {
                stamp += 1;
                let snapshot = runtime.snapshot();
                runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
                runtime
                    .resume_host(id, HostResponse::Integer { value: stamp })
                    .unwrap();
                let snapshot = runtime.snapshot();
                runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
            }
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(stamp, 2);
    assert_eq!(output_text(&output), "1,2\n10\n42");
}

#[test]
fn data_table_array_row_add_reserves_id_before_count() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm(
        "#DIMS COLUMNS, 1\n#DIM VALUES, 1\n#DIM COUNT_EVALS\n@SYSTEM_TITLE\nCOLUMNS:0 = \"v\"\nVALUES:0 = 7\nRESULT = DT_ROW_ADD(\"db\", COLUMNS, VALUES, COUNTED())\nRETURN\n@COUNTED()\n#FUNCTION\nCOUNT_EVALS++\nRETURNF 1\n",
    );
    let mut table = DataTable::new();
    assert!(table.add_column("v".into(), DataKind::Int64, true));
    runtime.data.data_tables.insert("db".into(), table);
    let id = loop {
        match runtime.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::HostRequest {
                id,
                request: HostRequest::TimePoint,
            } => break id,
            event => panic!("expected TimePoint request, got {event:?}"),
        }
    };
    assert!(
        runtime
            .inspect()
            .iter()
            .any(|(name, value)| name == "COUNT_EVALS" && *value == Value::Int(0))
    );
    runtime
        .resume_host(id, HostResponse::Integer { value: 1 })
        .unwrap();
    loop {
        match runtime.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert_eq!(
        runtime.data.data_tables[&EraString::from("db")].cell(1, "v", true),
        Some(&Some(DataValue::Int(7)))
    );
    assert!(
        runtime
            .inspect()
            .iter()
            .any(|(name, value)| name == "COUNT_EVALS" && *value == Value::Int(1))
    );
}

#[test]
fn data_table_lookup_and_sibling_caches_invalidate_on_mutation() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut first = DataTable::new();
    assert!(first.add_column("v".into(), DataKind::Int64, true));
    first.add_row(&[("v".into(), DataValue::Int(10))]).unwrap();
    first.add_row(&[("v".into(), DataValue::Int(20))]).unwrap();
    runtime.data.data_tables.insert("a".into(), first);
    runtime
        .data
        .data_tables
        .insert("b".into(), DataTable::new());
    let read = |runtime: &mut Vm| {
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_CELL_GET,
                &[
                    Value::String("a"),
                    Value::Int(2),
                    Value::String("v"),
                    Value::Int(1),
                ],
                "DT_CELL_GET",
                Span::default(),
            )
            .unwrap()
            .unwrap()
    };
    assert_eq!(read(&mut runtime), Value::Int(20));
    assert!(runtime.data_table_index_cache.is_some());
    let name = EraString::from("a");
    runtime
        .data_table_for_generation_mut(&name, None)
        .unwrap()
        .remove_row(1);
    assert!(runtime.data_table_index_cache.is_none());
    assert_eq!(read(&mut runtime), Value::Int(20));

    let limit = runtime.data_table_allocation_limit(&name, None);
    assert!(runtime.data_table_sibling_cache.is_some());
    runtime
        .data_table_for_generation_mut(&name, None)
        .unwrap()
        .remove_row(2);
    assert_eq!(runtime.data_table_allocation_limit(&name, None), limit);
    runtime
        .data_table_for_generation_mut(&EraString::from("b"), None)
        .unwrap()
        .add_column("x".into(), DataKind::Int64, true);
    assert!(runtime.data_table_sibling_cache.is_none());
    assert!(runtime.data_table_allocation_limit(&name, None) < limit);
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert!(restored.data_table_index_cache.is_none());
    assert!(restored.data_table_sibling_cache.is_none());
}

#[test]
fn alternating_table_caches_keep_budget_and_generation_accounting() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    for name in ["a", "b"] {
        let mut table = DataTable::new();
        assert!(table.add_column("v".into(), DataKind::String, true));
        for _ in 0..4 {
            table
                .add_row(&[("v".into(), DataValue::String("x".into()))])
                .unwrap();
        }
        runtime.data.data_tables.insert(name.into(), table);
    }
    let a = EraString::from("a");
    let b = EraString::from("b");
    let ga = runtime.capture_data_table_generation(&a).unwrap();
    let gb = runtime.capture_data_table_generation(&b).unwrap();
    for row in 0..4 {
        for (name, generation) in [(&a, ga), (&b, gb)] {
            let token = runtime
                .capture_data_table_row(name, Some(generation), row, false, Span::default())
                .unwrap()
                .unwrap();
            runtime
                .set_captured_data_table_cell(
                    token,
                    &EraString::from("v"),
                    Some(&DataValue::String("changed".into())),
                )
                .unwrap();
            runtime.release_data_table_row_capture(token);
        }
    }
    assert_eq!(runtime.data_table_index_cache_lru.len(), 1);
    assert_eq!(runtime.data_table_append_allocation_lru.len(), 1);
    let before_bytes = runtime.data.data_tables[&a].allocation_bytes().unwrap();
    let before_limit = runtime.data_table_allocation_limit(&b, Some(gb));
    assert_eq!(
        runtime
            .finish_data_table_select_with_generation(
                &a,
                Some("v = 'changed'"),
                None,
                None,
                Some(ga),
                Span::default()
            )
            .unwrap(),
        4
    );
    let indexed_bytes = runtime.data.data_tables[&a].allocation_bytes().unwrap();
    assert!(indexed_bytes > before_bytes);
    assert_eq!(
        runtime.data_table_allocation_limit(&b, Some(gb)),
        before_limit - (indexed_bytes - before_bytes)
    );
    let token = runtime
        .capture_data_table_row(&a, Some(ga), 0, false, Span::default())
        .unwrap()
        .unwrap();
    runtime
        .set_captured_data_table_cell(
            token,
            &EraString::from("v"),
            Some(&DataValue::String("changed".into())),
        )
        .unwrap();
    runtime.release_data_table_row_capture(token);
    assert_eq!(
        runtime.data.data_tables[&a].allocation_bytes(),
        Some(before_bytes)
    );
    let cached = runtime
        .data_table_append_allocation
        .iter()
        .chain(&runtime.data_table_append_allocation_lru)
        .find(|(name, generation, _)| name == &a && *generation == Some(ga));
    assert_eq!(cached.map(|(_, _, bytes)| *bytes), Some(before_bytes));
    assert_eq!(
        runtime.data_table_allocation_limit(&b, Some(gb)),
        before_limit
    );
    let retired = DataTable::new();
    let retired_bytes = retired.allocation_bytes().unwrap();
    runtime.data.retired_data_tables.insert(777, retired);
    let before = runtime.data_table_allocation_limit(&a, Some(ga));
    let expected = super::persistence::MAX_SNAPSHOT_TABLE_BYTES
        - a.utf16_len() * 2
        - b.utf16_len() * 2
        - runtime.data.data_tables[&b].allocation_bytes().unwrap()
        - retired_bytes;
    assert_eq!(before, expected);
    runtime
        .data_table_for_generation_mut(&b, Some(gb))
        .unwrap()
        .set_cell(
            1,
            "v",
            Some(&DataValue::String("longer value".repeat(100).into())),
            true,
        )
        .unwrap();
    let after = runtime.data_table_allocation_limit(&a, Some(ga));
    let expected = super::persistence::MAX_SNAPSHOT_TABLE_BYTES
        - a.utf16_len() * 2
        - b.utf16_len() * 2
        - runtime.data.data_tables[&b].allocation_bytes().unwrap()
        - retired_bytes;
    assert_eq!(after, expected);
    assert!(after < before);
    assert!(
        runtime
            .data_table_index_cache
            .iter()
            .chain(&runtime.data_table_index_cache_lru)
            .any(|(name, generation, _)| name == &a && *generation == Some(ga))
    );
    runtime.data.retired_data_tables.shift_remove(&777);
    runtime.prune_data_table_row_captures();
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert!(restored.data_table_index_cache_lru.is_empty());
    assert!(restored.data_table_append_allocation_lru.is_empty());
}

#[test]
fn table_index_cache_evicts_within_entry_and_byte_limits() {
    use crate::data_table::{DataKind, DataRow, DataValue, MAX_INDEX_BYTES};

    fn get(runtime: &mut Vm, name: &EraString, id: i64) -> Value {
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_CELL_GET,
                &[
                    Value::Text(name.clone()),
                    Value::Int(id),
                    Value::String("v"),
                    Value::Int(1),
                ],
                "DT_CELL_GET",
                Span::default(),
            )
            .unwrap()
            .unwrap()
    }

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let names = (0..70)
        .map(|index| EraString::from(format!("table{index}")))
        .collect::<Vec<_>>();
    for (index, name) in names.iter().enumerate() {
        let mut table = DataTable::new();
        assert!(table.add_column("v".into(), DataKind::Int64, true));
        table
            .add_row(&[("v".into(), DataValue::Int(index as i64))])
            .unwrap();
        runtime.data.data_tables.insert(name.clone(), table);
    }
    for name in &names {
        runtime.capture_data_table_generation(name).unwrap();
    }
    for (index, name) in names.iter().enumerate() {
        assert_eq!(get(&mut runtime, name, 1), Value::Int(index as i64));
    }
    assert!(
        runtime.data_table_index_cache_lru.len()
            + usize::from(runtime.data_table_index_cache.is_some())
            <= 64
    );
    runtime
        .data_table_for_generation_mut(&names[0], None)
        .unwrap()
        .set_cell(1, "v", Some(&DataValue::Int(777)), true)
        .unwrap();
    assert_eq!(get(&mut runtime, &names[0], 1), Value::Int(777));

    let large_names = [EraString::from("large-a"), EraString::from("large-b")];
    for (table_number, name) in large_names.iter().enumerate() {
        let mut table = DataTable::new();
        assert!(table.add_column("v".into(), DataKind::Int64, true));
        table.rows = (1..=105_000)
            .map(|id| DataRow {
                values: vec![
                    Some(DataValue::Int(id)),
                    Some(DataValue::Int(id + table_number as i64)),
                ],
            })
            .collect();
        table.next_id = 105_001;
        runtime.data.data_tables.insert(name.clone(), table);
        runtime.capture_data_table_generation(name).unwrap();
    }
    let total_table_bytes = runtime
        .data
        .data_tables
        .iter()
        .map(|(name, table)| name.utf16_len() * 2 + table.allocation_bytes().unwrap())
        .sum::<usize>();
    assert!(total_table_bytes <= super::persistence::MAX_SNAPSHOT_TABLE_BYTES);
    assert_eq!(
        get(&mut runtime, &large_names[0], 105_000),
        Value::Int(105_000)
    );
    assert_eq!(
        get(&mut runtime, &large_names[1], 105_000),
        Value::Int(105_001)
    );
    let index_bytes = runtime
        .data_table_index_cache
        .iter()
        .chain(&runtime.data_table_index_cache_lru)
        .map(|(_, _, cache)| cache.estimated_bytes().0)
        .sum::<usize>();
    assert!(index_bytes <= MAX_INDEX_BYTES);
    assert_eq!(
        get(&mut runtime, &large_names[0], 105_000),
        Value::Int(105_000)
    );
    runtime
        .data_table_for_generation_mut(&large_names[1], None)
        .unwrap()
        .set_cell(1, "v", Some(&DataValue::Int(999)), true)
        .unwrap();
    assert_eq!(get(&mut runtime, &large_names[1], 1), Value::Int(999));
}

#[test]
fn data_table_append_accounting_is_invalidated_by_mutation_and_restore() {
    use crate::data_table::DataValue;

    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\nRESULT = DT_COLUMN_ADD(\"db\", \"text\", \"string\")\nRESULT = DT_ROW_ADD(\"db\", \"text\", \"x\")\nINPUT\nRESULT = DT_ROW_ADD(\"db\", \"text\", \"y\")\nINPUT\nRETURN\n",
    );
    let mut stamp = 1;
    let mut reach_input = |runtime: &mut Vm| loop {
        match runtime.run(100) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::HostRequest { id, .. } => {
                runtime
                    .resume_host(id, HostResponse::Integer { value: stamp })
                    .unwrap();
                stamp += 1;
            }
            VmEvent::NeedInput { generation, .. } => break generation,
            event => panic!("expected row add/input, got {event:?}"),
        }
    };
    let generation = reach_input(&mut runtime);
    let name = brera_core::EraString::from("db");
    assert_eq!(
        runtime
            .data_table_append_allocation
            .as_ref()
            .map(|(_, _, bytes)| *bytes),
        runtime.data.data_tables[&name].allocation_bytes()
    );
    let saved = runtime.snapshot();
    let restored = Vm::restore(runtime.program.clone(), saved).unwrap();
    assert!(restored.data_table_append_allocation.is_none());
    runtime
        .data_table_for_generation_mut(&name, None)
        .unwrap()
        .set_cell(
            1,
            "text",
            Some(&DataValue::String("longer".repeat(1024).into())),
            true,
        )
        .unwrap();
    assert!(runtime.data_table_append_allocation.is_none());
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    reach_input(&mut runtime);
    assert_eq!(
        runtime
            .data_table_append_allocation
            .as_ref()
            .map(|(_, _, bytes)| *bytes),
        runtime.data.data_tables[&name].allocation_bytes()
    );
}

#[test]
fn printdata_borrowed_dispatch_preserves_target_and_output() {
    let mut vm = vm(
        "#DIM PICK\n@SYSTEM_TITLE\nPRINTDATAL PICK\nDATA first\nDATA second\nENDDATA\nPRINTVL PICK\nRETURN\n",
    );
    let event = vm.run(100);
    assert!(matches!(event, VmEvent::OutputBatch { .. }));
    assert!(matches!(vm.run(100), VmEvent::Halt { result: 0 }));
    let inspected = vm.inspect();
    assert!(
        inspected
            .iter()
            .any(|(name, value)| { name == "PICK" && matches!(value, Value::Int(0 | 1)) })
    );
}

#[test]
fn strdata_borrowed_dispatch_preserves_selected_string() {
    let mut vm = vm(
        "#DIMS OUT\n@SYSTEM_TITLE\nSTRDATA OUT\nDATA first\nDATA second\nENDDATA\nPRINTSL OUT:0\nRETURN\n",
    );
    let mut expected_rng = vm.data.rng.clone();
    let selected = expected_rng.next_int(2).unwrap() as usize;
    let VmEvent::OutputBatch { ops } = vm.run(100) else {
        panic!("STRDATA did not emit output");
    };
    assert!(matches!(
        ops.as_slice(),
        [OutputOp::Text { text }, OutputOp::Newline]
            if text.as_str() == Some(["first", "second"][selected])
    ));
    assert_eq!(vm.data.rng, expected_rng);
    assert!(matches!(vm.run(100), VmEvent::Halt { result: 0 }));
}

#[test]
fn empty_data_blocks_keep_following_instruction_order() {
    let mut vm = vm(
        "#DIMS OUT\n@SYSTEM_TITLE\nPRINTDATA\nENDDATA\nSTRDATA OUT\nENDDATA\nPRINTL done\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "done".into(),
                },
                OutputOp::Newline
            ]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { result: 0 }));
}

#[test]
fn skip_display_still_suppresses_printdata() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nSKIPDISP 1\nPRINTDATAL\nDATA hidden\nENDDATA\nSKIPDISP 0\nPRINTL done\nRETURN\n",
    );
    assert_eq!(
        vm.run(100),
        VmEvent::OutputBatch {
            ops: vec![
                OutputOp::Text {
                    text: "done".into(),
                },
                OutputOp::Newline,
            ]
        }
    );
    assert!(matches!(vm.run(100), VmEvent::Halt { result: 0 }));
}

#[test]
fn data_table_row_set_applies_pairs_before_later_expressions_and_restore() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm(r#"
#DIM READS
@SYSTEM_TITLE
PRINTVL DT_ROW_SET("db", 1, "first", 42, "second", READ_FIRST())
PRINTVL DT_CELL_GET("db", 1, "first", 1)
PRINTVL DT_CELL_GET("db", 1, "second", 1)
PRINTVL READS
RESULT = DT_CELL_SET("db", 1, "first", 3, 1)
RESULT = DT_CELL_SET("db", 1, "second", 0, 1)
PRINTVL DT_ROW_SET("db", 1, "first", 42, "second", DT_CELL_GET("db", 1, "first", 1))
PRINTVL DT_CELL_GET("db", 1, "first", 1)
PRINTVL DT_CELL_GET("db", 1, "second", 1)
RETURN
@READ_FIRST
#FUNCTION
READS++
RETURNF DT_CELL_GET("db", 1, "first", 1)
"#);
    let mut table = DataTable::new();
    assert!(table.add_column("first".into(), DataKind::Int64, true));
    assert!(table.add_column("second".into(), DataKind::Int64, true));
    table
        .add_row(&[
            ("first".into(), DataValue::Int(3)),
            ("second".into(), DataValue::Int(0)),
        ])
        .unwrap();
    runtime.data.data_tables.insert("db".into(), table);

    let snapshot = loop {
        match runtime.run(1) {
            VmEvent::Yield | VmEvent::OutputBatch { .. } => {
                let snapshot = runtime.snapshot();
                if snapshot.pending_expressions.iter().any(|pending| {
                    pending.machine().frames.iter().any(|frame| {
                        matches!(&frame.sink, super::super::ExpressionSink::DataTableRowPairValue { state, .. } if state.set && state.next == 1)
                    })
                }) {
                    break snapshot;
                }
            }
            event => panic!("expected suspended second pair, got {event:?}"),
        }
    };
    let encoded = rmp_serde::to_vec_named(&snapshot).unwrap();
    let snapshot = rmp_serde::from_slice(&encoded).unwrap();
    let restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    for mut runtime in [runtime, restored] {
        let mut output = Vec::new();
        loop {
            match runtime.run(100) {
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Halt { .. } => break,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert_eq!(output_text(&output), "2\n42\n42\n1\n2\n42\n42");
    }
}

#[test]
fn data_table_row_set_keeps_its_captured_table_between_pairs() {
    use crate::data_table::{DataKind, DataValue};

    let mut runtime = vm(r#"
@SYSTEM_TITLE
PRINTVL DT_CELL_GET("db", SET_RETIRED(), "second", 1)
RETURN
@SET_RETIRED
#FUNCTION
RESULT = DT_ROW_SET("db", 1, "first", 42, "second", REPLACE_TABLE())
RETURNF 1
@REPLACE_TABLE
#FUNCTION
#DIM SAVED
SAVED = DT_CELL_GET("db", 1, "first", 1)
RESULT = DT_RELEASE("db")
RESULT = DT_CREATE("db")
RETURNF SAVED
"#);
    let mut table = DataTable::new();
    assert!(table.add_column("first".into(), DataKind::Int64, true));
    assert!(table.add_column("second".into(), DataKind::Int64, true));
    table
        .add_row(&[
            ("first".into(), DataValue::Int(3)),
            ("second".into(), DataValue::Int(0)),
        ])
        .unwrap();
    runtime.data.data_tables.insert("db".into(), table);
    let VmEvent::OutputBatch { ops } = runtime.run(1_000) else {
        panic!("expected captured-table output");
    };
    assert_eq!(output_text(&ops), "42");
    assert!(runtime.data.retired_data_tables.is_empty());
}

#[test]
fn data_table_cell_gets_rejects_imported_non_strings_by_id() {
    let schema = "<xs:schema xmlns:xs='http://www.w3.org/2001/XMLSchema' xmlns:msdata='urn:schemas-microsoft-com:xml-msdata'><xs:element name='set' msdata:MainDataTable='db'><xs:complexType><xs:choice><xs:element name='db'><xs:complexType><xs:sequence><xs:element name='id' type='xs:long'/><xs:element name='bool' type='xs:boolean'/><xs:element name='single' type='xs:float'/><xs:element name='double' type='xs:double'/><xs:element name='decimal' type='xs:decimal'/><xs:element name='date' type='xs:dateTime' msdata:DateTimeMode='Unspecified'/><xs:element name='text' type='xs:string' minOccurs='0'/><xs:element name='null' type='xs:string' minOccurs='0'/></xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType><xs:unique name='id' msdata:PrimaryKey='true'><xs:selector xpath='.//db'/><xs:field xpath='id'/></xs:unique></xs:element></xs:schema>";
    let data = "<DocumentElement><db><id>1</id><bool>true</bool><single>1.5</single><double>1.5</double><decimal>2.25</decimal><date>2024-06-01T13:02:03</date><text>ok</text></db></DocumentElement>";
    let table =
        crate::data_table_xml::from_xml_with_timezone("db", schema, data, "Etc/UTC").unwrap();
    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    runtime.data.data_tables.insert("db".into(), table);
    for (column, expected) in [
        ("id", "1"),
        ("bool", "True"),
        ("single", "1.5"),
        ("double", "1.5"),
        ("decimal", "2.25"),
        ("date", "06/01/2024 13:02:03"),
    ] {
        let mut args = vec![
            Value::String("db"),
            Value::Int(0),
            Value::String(column),
            Value::Int(0),
        ];
        assert_eq!(
            runtime.eval_data_table_builtin(
                builtin_id::DT_CELL_GETS,
                &args,
                "DT_CELL_GETS",
                Span::default()
            ),
            Some(Ok(Value::String(expected)))
        );
        args[1] = Value::Int(1);
        args[3] = Value::Int(1);
        let Some(Err(VmEvent::Fault { fault })) = runtime.eval_data_table_builtin(
            builtin_id::DT_CELL_GETS,
            &args,
            "DT_CELL_GETS",
            Span::default(),
        ) else {
            panic!("{column} by id should fail");
        };
        assert_eq!(fault.code, "E_DT_VALUE_TYPE");
    }
    for (column, expected) in [("text", "ok"), ("null", "")] {
        let args = [
            Value::String("db"),
            Value::Int(1),
            Value::String(column),
            Value::Int(1),
        ];
        assert_eq!(
            runtime.eval_data_table_builtin(
                builtin_id::DT_CELL_GETS,
                &args,
                "DT_CELL_GETS",
                Span::default()
            ),
            Some(Ok(Value::String(expected)))
        );
    }
}

#[test]
fn captured_cell_cache_tracks_mutation_unique_indexes_and_row_removal() {
    use crate::data_table::{DataKind, DataValue, UniqueConstraint};

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut table = DataTable::new();
    assert!(table.add_column("name".into(), DataKind::String, true));
    table.constraints.push(UniqueConstraint {
        columns: vec![1],
        primary_key: false,
    });
    table
        .add_row(&[("name".into(), DataValue::String("alpha".into()))])
        .unwrap();
    table
        .add_row(&[("name".into(), DataValue::String("beta".into()))])
        .unwrap();
    let name = EraString::from("db");
    runtime.data.data_tables.insert(name.clone(), table);
    let generation = runtime.capture_data_table_generation(&name).unwrap();
    let values = |value: &str| {
        vec![(
            EraString::from("name"),
            Some(DataValue::String(value.into())),
        )]
    };
    assert_eq!(
        runtime
            .finish_data_table_row_add(
                name.clone(),
                &values("gamma"),
                Some(generation),
                3,
                Span::default()
            )
            .unwrap(),
        3
    );
    let token = runtime
        .capture_data_table_row(&name, Some(generation), 0, false, Span::default())
        .unwrap()
        .unwrap();
    runtime
        .set_captured_data_table_cell(
            token,
            &"name".into(),
            Some(&DataValue::String("delta".into())),
        )
        .unwrap();
    runtime.release_data_table_row_capture(token);
    assert_eq!(
        runtime
            .data_table_append_allocation
            .as_ref()
            .map(|entry| entry.2),
        runtime.data.data_tables[&name].allocation_bytes()
    );
    assert_eq!(
        runtime
            .finish_data_table_row_add(
                name.clone(),
                &values("alpha"),
                Some(generation),
                4,
                Span::default()
            )
            .unwrap(),
        4
    );
    let Err(VmEvent::Fault { fault }) = runtime.finish_data_table_row_add(
        name.clone(),
        &values("delta"),
        Some(generation),
        5,
        Span::default(),
    ) else {
        panic!("duplicate must fault")
    };
    assert_eq!(fault.code, "E_DT_UNIQUE");
    assert!(
        runtime
            .data_table_for_generation_mut(&name, Some(generation))
            .unwrap()
            .remove_row(1)
    );
    let token = runtime
        .capture_data_table_row(&name, Some(generation), 0, false, Span::default())
        .unwrap()
        .unwrap();
    runtime
        .set_captured_data_table_cell(
            token,
            &"name".into(),
            Some(&DataValue::String("zeta".into())),
        )
        .unwrap();
    runtime.release_data_table_row_capture(token);
    assert_eq!(
        runtime.data.data_tables[&name].cell(2, "name", true),
        Some(&Some(DataValue::String("zeta".into())))
    );
    assert_eq!(
        runtime
            .data_table_append_allocation
            .as_ref()
            .map(|entry| entry.2),
        runtime.data.data_tables[&name].allocation_bytes()
    );
    runtime.prune_data_table_row_captures();
    Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
}
#[test]
fn new_table_admission_includes_live_row_capture_budget() {
    use crate::data_table::{DataKind, DataValue};
    use crate::vm::persistence::MAX_SNAPSHOT_TABLE_BYTES;

    let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
    let mut table = DataTable::new();
    assert!(table.add_column("text".into(), DataKind::String, true));
    table
        .add_row(&[("text".into(), DataValue::String("".into()))])
        .unwrap();
    let name = EraString::from("db");
    let new_name = EraString::from("next");
    let target_bytes = DataTable::new().allocation_bytes().unwrap() + new_name.utf16_len() * 2;
    let base = table.allocation_bytes().unwrap() + name.utf16_len() * 2;
    let payload_len = MAX_SNAPSHOT_TABLE_BYTES - target_bytes - base - 16;
    table.rows[0].values[1] = Some(DataValue::String("x".repeat(payload_len).into()));
    assert_eq!(
        table.allocation_bytes().unwrap() + name.utf16_len() * 2 + target_bytes,
        MAX_SNAPSHOT_TABLE_BYTES
    );
    runtime.data.data_tables.insert(name.clone(), table);
    let token = runtime
        .capture_data_table_row(&name, None, 0, false, Span::default())
        .unwrap()
        .unwrap();
    let create = |runtime: &mut Vm| {
        runtime
            .eval_data_table_builtin(
                builtin_id::DT_CREATE,
                &[Value::String("next")],
                "DT_CREATE",
                Span::default(),
            )
            .unwrap()
            .unwrap()
    };
    assert_eq!(create(&mut runtime), Value::Int(0));
    runtime.release_data_table_row_capture(token);
    assert_eq!(create(&mut runtime), Value::Int(1));
}
