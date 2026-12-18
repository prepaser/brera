use super::*;

#[test]
fn row_add_restores_a_detached_receiver_at_its_host_wait() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nPRINTVL DT_SELECT(\"db\", R18_ADD())\nPRINTVL DT_EXIST(\"db\")\nRETURN\n\
         @R18_ADD\n#FUNCTIONS\nRESULT=DT_ROW_ADD(\"db\",\"value\",R18_RELEASE())\nRETURNF \"\"\n\
         @R18_RELEASE\n#FUNCTIONS\nDT_RELEASE \"db\"\nRESULT = GETTIME()\nRETURNF \"added\"\n",
    );
    let mut table = DataTable::new();
    assert!(table.add_column("value".into(), crate::data_table::DataKind::String, true));
    runtime.data.data_tables.insert("db".into(), table);
    let VmEvent::HostRequest {
        id,
        request: HostRequest::TimePoint,
    } = runtime.run(1_000)
    else {
        panic!("expected row timestamp request");
    };
    runtime
        .resume_host(id, HostResponse::Integer { value: 100 })
        .unwrap();
    assert!(matches!(
        runtime.run(1_000),
        VmEvent::HostRequest {
            request: HostRequest::Clock,
            ..
        }
    ));
    assert!(
        !runtime
            .data
            .data_tables
            .contains_key(&brera_core::EraString::from("db"))
    );
    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    let VmEvent::HostRequest {
        id,
        request: HostRequest::Clock,
    } = runtime.run(1)
    else {
        panic!("expected restored clock wait");
    };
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
    let VmEvent::OutputBatch { ops } = runtime.run(1_000) else {
        panic!("expected captured-table output");
    };
    assert_eq!(output_text(&ops), "1\n0");
    assert!(matches!(runtime.run(1_000), VmEvent::Halt { .. }));
    assert!(runtime.data.retired_data_tables.is_empty());
}
