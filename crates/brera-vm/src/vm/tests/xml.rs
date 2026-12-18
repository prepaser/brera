use super::*;
use crate::{vm::ExpressionSink, xml_arena::XmlNodeId};
use brera_core::EraString;

fn run_output(vm: &mut Vm) -> Vec<OutputOp> {
    let mut output = Vec::new();
    for _ in 0..100 {
        match vm.run(1_000) {
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return output,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML test did not halt")
}

#[test]
fn named_xml_queries_reuse_bounded_cache_and_invalidate_on_mutation() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"a\",\"<root>a</root>\")\nRESULT=XML_DOCUMENT(\"b\",\"<root>b</root>\")\nRESULT=XML_DOCUMENT(\"c\",\"<root>c</root>\")\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nRESULT=XML_GET_BYNAME(\"b\",\"/root\",1,1)\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nRESULT=XML_GET_BYNAME(\"c\",\"/root\",1,1)\nRETURN\n",
    );
    run_output(&mut runtime);
    let cached = runtime
        .xml_query_cache
        .iter()
        .map(|(name, _, _)| name.to_string_lossy())
        .collect::<Vec<_>>();
    assert_eq!(cached, ["b", "a", "c"]);
    assert!(
        runtime
            .xml_query_cache
            .iter()
            .map(|(_, arena, _)| arena.estimated_serialized_bytes())
            .sum::<usize>()
            <= super::super::persistence::MAX_SNAPSHOT_XML_BYTES
    );
    let restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert!(restored.xml_query_cache.is_empty());

    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"a\",\"<root>old</root>\")\nRESULT=XML_DOCUMENT(\"b\",\"<root>other</root>\")\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nRESULT=XML_GET_BYNAME(\"b\",\"/root\",1,1)\nRESULT=XML_SET_BYNAME(\"a\",\"/root\",\"new\",0,1)\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nPRINTSL RESULTS:0\nRETURN\n",
    );
    assert_eq!(run_output(&mut runtime), text_lines(&["new"]));
    let cached = runtime
        .xml_query_cache
        .iter()
        .map(|(name, _, _)| name.to_string_lossy())
        .collect::<Vec<_>>();
    assert_eq!(cached, ["b", "a"]);

    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"a\",\"<root>old</root>\")\nRESULT=XML_DOCUMENT(\"b\",\"<root>other</root>\")\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nRESULT=XML_GET_BYNAME(\"b\",\"/root\",1,1)\nRESULT=XML_DOCUMENT(\"c\",\"<root>temp</root>\")\nRESULT=XML_RELEASE(\"c\")\nRESULT=XML_REPLACE(\"a\",\"<root>latest</root>\")\nRESULT=XML_GET_BYNAME(\"a\",\"/root\",1,1)\nPRINTSL RESULTS:0\nRETURN\n",
    );
    assert_eq!(run_output(&mut runtime), text_lines(&["latest"]));
    let cached = runtime
        .xml_query_cache
        .iter()
        .map(|(name, _, _)| name.to_string_lossy())
        .collect::<Vec<_>>();
    assert_eq!(cached, ["b", "a"]);
}

#[test]
fn named_xml_mutations_reuse_unchanged_arenas_and_invalidate_on_replace() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"a\",\"<root id='same'><x/></root>\")\nRESULT=XML_SET_BYNAME(\"a\",\"/root/@id\",\"same\",0,1)\nINPUT\nRESULT=XML_SET_BYNAME(\"a\",\"/root/@id\",\"same\",0,1)\nINPUT\nRESULT=XML_SET_BYNAME(\"a\",\"/root/@id\",\"changed\",0,1)\nPRINTVL XML_GET_BYNAME(\"a\",\"/root/@id\",1,1)\nPRINTSL RESULTS:0\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    assert_eq!(runtime.xml_query_cache.len(), 1);
    let original = runtime.xml_query_cache[0].1.clone();
    assert!(!original.needs_pruning());
    assert!(runtime.xml_cleanup_pending.is_empty());
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    let generation = run_to_input(&mut runtime);
    assert!(runtime.xml_query_cache[0].1.shares_storage_with(&original));
    assert!(!runtime.xml_query_cache[0].1.needs_pruning());
    assert!(runtime.xml_cleanup_pending.is_empty());

    let snapshot = runtime.snapshot();
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    assert!(restored.xml_query_cache.is_empty());
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(run_output(&mut restored), text_lines(&["1", "changed"]));
}

#[test]
fn invalid_namespace_update_keeps_the_registered_document() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"doc\",\"<root xmlns:p='urn:p'><x/></root>\")\nINPUT\nRESULT=XML_SET_BYNAME(\"doc\",\"/root/namespace::p\",\"\")\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    let original = runtime.data.xml_documents[&EraString::from("doc")].clone();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    let fault = loop {
        match runtime.run(1000) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::Fault { fault } => break fault,
            event => panic!("expected invalid XML fault, got {event:?}"),
        }
    };
    assert_eq!(fault.code, "E_XML_SERIALIZE");
    assert_eq!(
        runtime.data.xml_documents[&EraString::from("doc")],
        original
    );
}

#[test]
fn saved_registered_xml_uses_the_loaded_tree_for_string_and_xpath() {
    let config = ExtendedDataConfig {
        save_xmls: vec!["doc".into()],
        ..ExtendedDataConfig::default()
    };
    let mut runtime = vm_with_extended(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"doc\",\"<root><x/></root>\")\nRESULT=XML_SET_BYNAME(\"doc\",\"/root/x\",\" \",0,1)\nINPUT\nPRINTVL XML_GET_BYNAME(\"doc\",\"/root/x/text()\")\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n",
        config,
    );
    let generation = run_to_input(&mut runtime);
    let document = runtime.save_document("slot".into()).unwrap();
    let mut snapshot = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    snapshot.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        run_output(&mut snapshot),
        text_lines(&["1", "<root><x> </x></root>"])
    );

    runtime.load_document(0, &document).unwrap();
    runtime.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        run_output(&mut runtime),
        text_lines(&["0", "<root><x></x></root>"])
    );
}

#[test]
fn live_xml_arenas_are_rescheduled_on_restore_and_then_settle() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT=XML_DOCUMENT(\"a\",\"<root xmlns:p='u'/>\")\nRESULT=XML_SET_BYNAME(\"a\",\"/root/namespace::p\",\"v\")\nINPUT\nPRINTVL XML_GET_BYNAME(\"a\",\"/root/namespace::p\",1,1)\nPRINTSL RESULTS:0\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    assert_eq!(runtime.xml_live_arenas.len(), 1);
    assert!(runtime.xml_cleanup_pending.is_empty());

    let mut restored = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
    assert_eq!(restored.xml_cleanup_pending.len(), 1);
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(run_output(&mut restored), text_lines(&["1", "v"]));
    assert!(restored.xml_cleanup_pending.is_empty());
    assert_eq!(restored.xml_live_arenas.len(), 1);
}

#[test]
fn xml_string_source_writeback_reevaluates_index_after_mutation() {
    for (call, updated) in [
        (
            "XML_SET(XSTORE:GETIDX(), \"/root/x\", CHANGE(), 0, 1)",
            "<root><x>new</x></root>",
        ),
        (
            "XML_ADDNODE(XSTORE:GETIDX(), \"/root/x\", NODE())",
            "<root><x><y /></x></root>",
        ),
        (
            "XML_REMOVENODE(XSTORE:GETIDX(), \"/root/x\", FLAG())",
            "<root></root>",
        ),
        (
            "XML_REPLACE(XSTORE:GETIDX(), \"/root/x\", \"<y/>\", FLAG())",
            "<root><y /></root>",
        ),
    ] {
        let source = format!(
            "#DIMS XSTORE, 2\n#DIM IX\n#DIM HITS\n@SYSTEM_TITLE\nXSTORE:0 = \"<root><x/></root>\"\nXSTORE:1 = \"<root><other/></root>\"\nPRINTVL {call}\nPRINTSL XSTORE:0\nPRINTSL XSTORE:1\nPRINTVL HITS\nRETURN\n@GETIDX\n#FUNCTION\nHITS += 1\nIF HITS == 2\nRESULT = GETTIME()\nENDIF\nRETURNF IX\n@CHANGE\n#FUNCTIONS\nIX = 1\nRETURNF \"new\"\n@NODE\n#FUNCTIONS\nIX = 1\nRETURNF \"<y/>\"\n@FLAG\n#FUNCTION\nIX = 1\nRETURNF 1\n"
        );
        let mut vm = vm(&source);
        let mut output = Vec::new();
        let mut restored = false;
        for _ in 0..2_000 {
            match vm.run(1) {
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::Clock,
                } => {
                    assert!(!restored, "{call}");
                    vm = Vm::restore(vm.program.clone(), vm.snapshot())
                        .expect("restore XML writeback");
                    vm.resume_host(
                        id,
                        HostResponse::Clock {
                            packed: 20300102030405,
                            text: "2030/01/02 03:04:05".into(),
                            milliseconds: 0,
                        },
                    )
                    .unwrap();
                    restored = true;
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Halt { .. } => break,
                event => panic!("{call}: {event:?}"),
            }
        }
        assert!(restored, "{call}");
        assert_eq!(
            output,
            text_lines(&["1", "<root><x/></root>", updated, "2"]),
            "{call}"
        );
    }
}

#[test]
fn xml_string_source_writeback_rejects_invalid_later_index() {
    let mut vm = vm(
        "#DIMS XSTORE, 2\n#DIM IX\n@SYSTEM_TITLE\nXSTORE:0 = \"<root>old</root>\"\nPRINTVL XML_SET(XSTORE:IX, \"/root\", CHANGE(), 0, 1)\nRETURN\n@CHANGE\n#FUNCTIONS\nIX = 2\nRETURNF \"new\"\n",
    );
    let fault = loop {
        match vm.run(1_000) {
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            VmEvent::Fault { fault } => break fault,
            event => panic!("unexpected event: {event:?}"),
        }
    };
    assert_eq!(fault.code, "E_INDEX_RANGE");
    let variable = vm.resolve_variable("XSTORE").unwrap();
    assert_eq!(
        vm.get_checked(variable, &[0], Span::default()).unwrap(),
        Value::String("<root>old</root>")
    );
}

#[test]
fn xml_immediate_local_selection_can_write_back() {
    for (expression, expected) in [
        ("XML_REMOVENODE(XSTORE:0, \"/root/x\")", "<root></root>"),
        (
            "XML_REPLACE(XSTORE:0, \"/root/x\", \"<y/>\")",
            "<root><y /></root>",
        ),
    ] {
        let source = format!(
            "#DIMS XSTORE, 2\n@SYSTEM_TITLE\nXSTORE:0 = \"<root><x/></root>\"\nPRINTVL {expression}\nPRINTSL XSTORE:0\nRETURN\n"
        );
        assert_eq!(run_output(&mut vm(&source)), text_lines(&["1", expected]));
    }
}

#[test]
fn xml_set_multiple_matches_still_writes_back_to_current_index() {
    let mut vm = vm(
        "#DIMS XSTORE, 2\n#DIM IX\n@SYSTEM_TITLE\nXSTORE:0 = \"<root><x/><x/></root>\"\nXSTORE:1 = \"<other/>\"\nPRINTVL XML_SET(XSTORE:IX, \"/root/x\", CHANGE(), 0, 1)\nPRINTSL XSTORE:0\nPRINTSL XSTORE:1\nRETURN\n@CHANGE\n#FUNCTIONS\nIX = 1\nRETURNF \"new\"\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["2", "<root><x/><x/></root>", "<root><x /><x /></root>"])
    );
}

#[test]
fn xml_preflight_checks_source_and_xpath_before_later_arguments() {
    for (expression, code) in [
        ("XML_GET(\"<root\", PATH_EXPR())", "E_XML_PARSE"),
        ("XML_SET(SRC, \"/[\", VALUE_EXPR(), 0, 1)", "E_XML_XPATH"),
    ] {
        let source = format!(
            "#DIMS SRC\n#DIM HITS\n@SYSTEM_TITLE\nSRC = \"<root/>\"\nPRINTVL {expression}\nRETURN\n@PATH_EXPR\n#FUNCTIONS\nHITS += 1\nRETURNF \"/root\"\n@VALUE_EXPR\n#FUNCTIONS\nHITS += 1\nRETURNF \"changed\"\n"
        );
        let mut vm = vm(&source);
        let fault = loop {
            match vm.run(1_000) {
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                VmEvent::Fault { fault } => break fault,
                event => panic!("{expression}: {event:?}"),
            }
        };
        assert_eq!(fault.code, code);
        assert_eq!(vm.evaluate_expression("HITS"), Ok(Value::Int(0)));
    }
}

#[test]
fn xml_get_observes_mutations_after_xpath_preflight() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(7, \"<root><x/></root>\")\nPRINTVL XML_GET(7, \"/root/x\", 0, ADD())\nRETURN\n@ADD\n#FUNCTION\nRESULT = XML_ADDNODE(7, \"/root\", \"<x/>\", 0, 1)\nRETURNF 0\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["2"]));
}

#[test]
fn xml_namespace_mutations_preserve_owner_and_pending_selection() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(7, \"<root xmlns:x='urn:x'><x:item/></root>\")\nPRINTVL XML_SET(7, \"/root/namespace::*[name()='x']\", \"urn:y\")\nPRINTSL XML_TOSTR(7)\nPRINTVL XML_GET(7, \"/*/*/namespace::*[name()='x']\", 1)\nPRINTSL RESULTS:0\nPRINTVL XML_REMOVEATTRIBUTE(7, \"/root/namespace::*[name()='x']\", WAIT_FLAG())\nPRINTSL XML_TOSTR(7)\nPRINTVL XML_GET(7, \"/*/*/namespace::*[name()='x']\")\nRETURN\n@WAIT_FLAG\n#FUNCTION\nRESULT = GETTIME()\nRETURNF 1\n",
    );
    let mut output = Vec::new();
    let mut restored = false;
    for _ in 0..2_000 {
        match vm.run(1) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                let bytes = rmp_serde::to_vec_named(&vm.snapshot()).unwrap();
                let snapshot = rmp_serde::from_slice(&bytes).unwrap();
                vm = Vm::restore(vm.program.clone(), snapshot)
                    .expect("restore XML namespace selection");
                vm.resume_host(
                    id,
                    HostResponse::Clock {
                        packed: 20300102030405,
                        text: "2030/01/02 03:04:05".into(),
                        milliseconds: 0,
                    },
                )
                .unwrap();
                restored = true;
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(restored);
    assert_eq!(
        output,
        text_lines(&[
            "1",
            "<root xmlns:x=\"urn:y\"><x:item xmlns:x=\"urn:x\" /></root>",
            "1",
            "urn:y",
            "1",
            "<root><x:item xmlns:x=\"urn:x\" /></root>",
            "0"
        ])
    );
}

#[test]
fn nested_local_xml_arenas_obey_snapshot_budget() {
    let xml = format!("<root>{}</root>", "<x/>".repeat(30_000));
    for (depth, expected_limit) in [(20, false), (30, true)] {
        let source = format!(
            "#DIMS SRC\n@SYSTEM_TITLE\nSRC = \"{xml}\"\nPRINTVL XML_ADDNODE(SRC, \"/root\", NEST({depth}), 0, 1)\nRETURN\n@NEST(N)\n#FUNCTIONS\n#DIM DYNAMIC N\nIF N == 0\nRESULT = GETTIME()\nRETURNF \"<y/>\"\nENDIF\nRESULT = XML_ADDNODE(SRC, \"/root\", NEST(N-1), 0, 1)\nRETURNF \"<y/>\"\n"
        );
        let mut vm = vm(&source);
        loop {
            match vm.run(100_000) {
                VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                VmEvent::HostRequest {
                    request: HostRequest::Clock,
                    ..
                } => {
                    assert!(!expected_limit, "depth {depth} exceeded the budget");
                    Vm::restore(vm.program.clone(), vm.snapshot())
                        .expect("admitted XML state must restore");
                    break;
                }
                VmEvent::Fault { fault } => {
                    assert!(expected_limit, "depth {depth}: {fault:?}");
                    assert_eq!(fault.code, "E_XML_LIMIT");
                    break;
                }
                event => panic!("depth {depth}: {event:?}"),
            }
        }
    }
}

#[test]
fn xml_get_byname_checks_source_before_path() {
    let mut vm = vm(
        "#DIM HITS\n@SYSTEM_TITLE\nPRINTVL XML_GET_BYNAME(\"missing\", PATH_EXPR())\nPRINTVL HITS\nRETURN\n@PATH_EXPR\n#FUNCTIONS\nHITS += 1\nRETURNF \"/root\"\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["-1", "0"]));
}

#[test]
fn xml_empty_mutation_selection_skips_later_flags() {
    let mut vm = vm(
        "#DIM HITS\n@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root/>\")\nPRINTVL XML_REMOVENODE_BYNAME(\"doc\", \"/root/missing\", FLAG_EXPR())\nPRINTVL XML_REPLACE_BYNAME(\"doc\", \"/root/missing\", \"<x/>\", FLAG_EXPR())\nPRINTVL HITS\nRETURN\n@FLAG_EXPR\n#FUNCTION\nHITS += 1\nRETURNF 1\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["0", "0", "0"]));
}

#[test]
fn xml_mutations_check_missing_source_before_path() {
    let mut vm = vm(
        "#DIM HITS\n@SYSTEM_TITLE\nPRINTVL XML_SET_BYNAME(\"missing\", PATH_EXPR(), \"value\")\nPRINTVL XML_REMOVENODE_BYNAME(\"missing\", PATH_EXPR())\nPRINTVL XML_ADDNODE_BYNAME(\"missing\", PATH_EXPR(), \"<root/>\")\nPRINTVL XML_REPLACE_BYNAME(\"missing\", PATH_EXPR(), \"<root/>\")\nPRINTVL HITS\nRETURN\n@PATH_EXPR\n#FUNCTIONS\nHITS += 1\nRETURNF \"/root\"\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["-1", "-1", "-1", "-1", "0"])
    );
}

#[test]
fn xml_arguments_follow_native_order() {
    let mut vm = vm(
        "#DIM ORDER\n@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root/>\")\nPRINTVL XML_SET_BYNAME(SOURCE_EXPR(), PATH_EXPR(), VALUE_EXPR(), ALL_EXPR(), STYLE_EXPR())\nPRINTVL ORDER\nORDER = 0\nPRINTVL XML_REPLACE_BYNAME(SOURCE_EXPR(), PATH_EXPR(), NODE_EXPR(), ALL_EXPR())\nPRINTVL ORDER\nORDER = 0\nPRINTVL XML_ADDNODE_BYNAME(SOURCE_EXPR(), PATH_EXPR(), NODE_EXPR(), METHOD_EXPR(), ALL_EXPR())\nPRINTVL ORDER\nRETURN\n@SOURCE_EXPR\n#FUNCTIONS\nORDER = ORDER * 10 + 1\nRETURNF \"doc\"\n@PATH_EXPR\n#FUNCTIONS\nORDER = ORDER * 10 + 2\nRETURNF \"/root\"\n@VALUE_EXPR\n#FUNCTIONS\nORDER = ORDER * 10 + 3\nRETURNF \"new\"\n@NODE_EXPR\n#FUNCTIONS\nORDER = ORDER * 10 + 3\nRETURNF \"<root/>\"\n@ALL_EXPR\n#FUNCTION\nORDER = ORDER * 10 + 4\nRETURNF 0\n@STYLE_EXPR\n#FUNCTION\nORDER = ORDER * 10 + 5\nRETURNF 1\n@METHOD_EXPR\n#FUNCTION\nORDER = ORDER * 10 + 5\nRETURNF 0\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["1", "12453", "1", "3124", "1", "51243"])
    );
}

#[test]
fn xml_release_recreate_keeps_old_source_detached() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root>old</root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", RELEASE_RECREATE(), 1, 1)\nPRINTSL RESULTS:0\nPRINTSL XML_TOSTR(\"doc\")\nPRINTVL XML_SET_BYNAME(\"doc\", RELEASE_RECREATE(), \"changed\", 0, 1)\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@RELEASE_RECREATE\n#FUNCTIONS\nRESULT = XML_RELEASE(\"doc\")\nRESULT = XML_DOCUMENT(\"doc\", \"<root>new</root>\")\nRETURNF \"/root\"\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["1", "old", "<root>new</root>", "1", "<root>new</root>"])
    );
    assert!(vm.data.xml_retired_documents.is_empty());
}

#[test]
fn xml_whole_replace_detaches_captured_source() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root>old</root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", WHOLE_REPLACE_PATH(), 1, 1)\nPRINTSL RESULTS:0\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@WHOLE_REPLACE_PATH\n#FUNCTIONS\nRESULT = XML_REPLACE(\"doc\", \"<root>new</root>\")\nRETURNF \"/root\"\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["1", "old", "<root>new</root>"])
    );
}

#[test]
fn xml_release_missing_document_returns_zero() {
    let mut vm = vm("@SYSTEM_TITLE\nPRINTVL XML_RELEASE(\"missing\")\nRETURN\n");
    assert_eq!(run_output(&mut vm), text_lines(&["0"]));
}

#[test]
fn xml_source_identity_survives_host_snapshot() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root>old</root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", HOST_PATH(), 1, 1)\nPRINTSL RESULTS:0\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@HOST_PATH\n#FUNCTIONS\nRESULT = XML_SET_BYNAME(\"doc\", \"/root\", \"changed\", 0, 1)\nRESULT = XML_RELEASE(\"doc\")\nRESULT = XML_DOCUMENT(\"doc\", \"<root>new</root>\")\nRESULT = GETTIME()\nRETURNF \"/root\"\n",
    );
    let mut output = Vec::new();
    for _ in 0..1_000 {
        match vm.run(1) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                let program = vm.program.clone();
                vm = Vm::restore(program, vm.snapshot()).expect("restore XML host snapshot");
                vm.resume_host(
                    id,
                    HostResponse::Clock {
                        packed: 20300102030405,
                        text: "2030/01/02 03:04:05".into(),
                        milliseconds: 0,
                    },
                )
                .expect("resume XML host expression");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "changed", "<root>new</root>"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML host snapshot test did not halt")
}

#[test]
fn xml_nested_output_flag_keeps_detached_source_alive() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root>old</root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root\", XML_RELEASE(\"doc\") + XML_DOCUMENT(\"doc\", \"<root>new</root>\") + XML_SET_BYNAME(\"doc\", \"/root\", \"changed\", 0, 1), 1)\nPRINTSL RESULTS:0\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["1", "old", "<root>changed</root>"])
    );
}

#[test]
fn xml_add_keeps_preflight_selection_when_payload_adds_match() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x>old</x></root>\")\nPRINTVL XML_ADDNODE_BYNAME(\"doc\", \"/root/x\", ADD_MATCH(), 0, 1)\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x[1]/y\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x[2]/y\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x[1]\", 1, 1)\nPRINTSL RESULTS:0\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x[2]\", 1, 1)\nPRINTSL RESULTS:0\nRETURN\n@ADD_MATCH\n#FUNCTIONS\nRESULT = XML_ADDNODE_BYNAME(\"doc\", \"/root/x\", \"<x>new</x>\", 1, 1)\nRETURNF \"<y>+y</y>\"\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&["1", "0", "1", "1", "new", "1", "old+y"])
    );
}

#[test]
fn xml_remove_keeps_preflight_selection_when_set_all_adds_match() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x>old</x></root>\")\nPRINTVL XML_REMOVENODE_BYNAME(\"doc\", \"/root/x\", REMOVE_MATCH())\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x\")\nRETURN\n@REMOVE_MATCH\n#FUNCTION\nRESULT = XML_ADDNODE_BYNAME(\"doc\", \"/root\", \"<x>new</x>\", 0, 1)\nRETURNF 1\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["1", "1"]));
}

#[test]
fn xml_replace_keeps_preflight_selection_when_set_all_adds_match() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x>old</x></root>\")\nPRINTVL XML_REPLACE_BYNAME(\"doc\", \"/root/x\", \"<y/>\", REPLACE_MATCH())\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/y\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x\")\nRETURN\n@REPLACE_MATCH\n#FUNCTION\nRESULT = XML_ADDNODE_BYNAME(\"doc\", \"/root\", \"<x>new</x>\", 0, 1)\nRETURNF 1\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["1", "1", "1"]));
}

#[test]
fn xml_replace_shared_child_moves_one_replacement() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x/><x/></root>\")\nPRINTVL XML_REPLACE_BYNAME(\"doc\", \"/root/x\", \"<y/>\", 1)\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/y\")\nRETURN\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["2", "0", "1"]));
}

#[test]
fn xml_add_detached_target_is_not_a_fault() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x/></root>\")\nPRINTVL XML_ADDNODE_BYNAME(\"doc\", \"/root/x\", DETACH_MATCH(), 0, 1)\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x\")\nRETURN\n@DETACH_MATCH\n#FUNCTIONS\nRESULT = XML_REMOVENODE_BYNAME(\"doc\", \"/root/x\", 1)\nRETURNF \"<y/>\"\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["1", "0"]));
}

#[test]
fn xml_pending_selection_survives_host_snapshot_restore() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><x/></root>\")\nPRINTVL XML_ADDNODE_BYNAME(\"doc\", PATH_WAIT(), \"<a/>\", 0, 1)\nPRINTVL XML_ADDNODE_BYNAME(\"doc\", \"/root/x\", PAYLOAD_WAIT(), 0, 1)\nPRINTVL XML_REMOVENODE_BYNAME(\"doc\", \"/root/x\", ALL_WAIT())\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/x\")\nRETURN\n@PATH_WAIT\n#FUNCTIONS\nRESULT = GETTIME()\nRETURNF \"/root/x\"\n@PAYLOAD_WAIT\n#FUNCTIONS\nRESULT = GETTIME()\nRETURNF \"<b/>\"\n@ALL_WAIT\n#FUNCTION\nRESULT = GETTIME()\nRETURNF 1\n",
    );
    let mut output = Vec::new();
    for _ in 0..2_000 {
        match vm.run(1) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                let program = vm.program.clone();
                let snapshot = vm.snapshot();
                let mut invalid = snapshot.clone();
                let selection = invalid
                    .pending_expressions
                    .iter_mut()
                    .flat_map(|pending| &mut pending.machine_mut().frames)
                    .find_map(|frame| match &mut frame.sink {
                        ExpressionSink::XmlAddOrdered { state, .. } => state.selection.as_mut(),
                        _ => None,
                    });
                if let Some(selection) = selection
                    && !selection.nodes.is_empty()
                {
                    selection.nodes[0] = XmlNodeId(0);
                    assert!(matches!(
                        Vm::restore(program.clone(), invalid),
                        Err(SnapshotError::Malformed("XML selection nodes"))
                    ));
                }
                vm = Vm::restore(program, snapshot).expect("restore XML selection snapshot");
                vm.resume_host(
                    id,
                    HostResponse::Clock {
                        packed: 20300102030405,
                        text: "2030/01/02 03:04:05".into(),
                        milliseconds: 0,
                    },
                )
                .expect("resume XML selection expression");
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => {
                assert_eq!(output, text_lines(&["1", "1", "1", "0"]));
                return;
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
    panic!("XML pending selection snapshot test did not halt");
}

#[test]
fn xml_live_text_survives_queries_mutations_and_quick_restore() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(7, \"<root><x/><y/></root>\")\nRESULT = XML_SET(7, \"/root/x\", \" \", 0, 1)\nRESULT = XML_DOCUMENT(8, \"<root><x/></root>\")\nRESULT = XML_SET(8, \"/root/x\", \"\", 0, 1)\nRESULT = XML_DOCUMENT(9, \"<root><x>&#32;</x></root>\")\nINPUT\nPRINTVL XML_GET(7, \"/root/x/text()\")\nPRINTVL XML_GET(8, \"/root/x/text()\")\nPRINTVL XML_GET(9, \"/root/x/text()\")\nRESULT = XML_SET(7, \"/root/y\", \"ok\", 0, 1)\nPRINTSL XML_TOSTR(7)\nRETURN\n",
    );
    let generation = run_to_input(&mut runtime);
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.xml_arenas.len(), 3);
    let mut restored = Vm::restore(runtime.program.clone(), snapshot).unwrap();
    restored.resume_input(generation, Value::Int(0)).unwrap();
    assert_eq!(
        run_output(&mut restored),
        text_lines(&["1", "1", "1", "<root><x> </x><y>ok</y></root>"])
    );
}

#[test]
fn xml_get_and_set_use_logical_xpath_text_runs() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(7, \"<root>abc<![CDATA[def]]>ghi</root>\")\nPRINTVL XML_GET(7, \"/root[text()='abcdefghi']\")\nPRINTVL XML_GET(7, \"/root[text()='abc']\")\nPRINTVL XML_SET(7, \"/root/text()\", \"X\")\nPRINTSL XML_TOSTR(7)\nRETURN\n",
    );
    assert_eq!(
        run_output(&mut runtime),
        text_lines(&["1", "0", "1", "<root>X<![CDATA[def]]>ghi</root>"])
    );
}

#[test]
fn xml_release_during_path_evaluation_keeps_captured_live_document() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root/>\")\nRESULT = XML_SET_BYNAME(\"doc\", \"/root\", \" \", 0, 1)\nPRINTVL XML_GET_BYNAME(\"doc\", XML_RELEASE(\"doc\") ? \"/root/text()\" # \"/missing\")\nRETURN\n",
    );
    assert_eq!(run_output(&mut runtime), text_lines(&["1"]));
}

#[test]
fn xml_get_preserves_positional_selection_across_mutation_and_restore() {
    for (path, expected) in [
        ("/root/item[1]", ["1", "a", ""]),
        ("/root/item", ["1", "b", ""]),
        ("(/root/item)[1]", ["1", "b", ""]),
        ("/root/item[position()>0]", ["2", "a", "b"]),
        ("/root/item[1]/text()", ["1", "a", ""]),
        ("/root/item[1]/../item", ["1", "b", ""]),
    ] {
        let source = format!(
            "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"{path}\", 1, MUTATE())\nPRINTSL RESULTS:0\nPRINTSL RESULTS:1\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@MUTATE\n#FUNCTION\nRESULT = XML_REMOVENODE_BYNAME(\"doc\", \"/root/item[1]\")\nRESULT = GETTIME()\nRETURNF 1\n"
        );
        let mut vm = vm(&source);
        let mut output = Vec::new();
        let mut restored = false;
        for _ in 0..10_000 {
            match vm.run(1_000) {
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::Clock,
                } => {
                    let bytes = rmp_serde::to_vec_named(&vm.snapshot()).unwrap();
                    let snapshot = rmp_serde::from_slice(&bytes).unwrap();
                    vm = Vm::restore(vm.program.clone(), snapshot)
                        .expect("restore captured XML query");
                    vm.resume_host(
                        id,
                        HostResponse::Clock {
                            packed: 0,
                            text: String::new(),
                            milliseconds: 0,
                        },
                    )
                    .unwrap();
                    restored = true;
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Halt { .. } => break,
                event => panic!("{path}: {event:?}"),
            }
        }
        assert!(restored, "{path}");
        assert_eq!(
            output,
            text_lines(&[
                expected[0],
                expected[1],
                expected[2],
                "<root><item>b</item></root>"
            ]),
            "{path}"
        );
    }
}

#[test]
fn xml_set_preserves_detached_positional_node_after_suspension() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_SET_BYNAME(\"doc\", \"/root/item[1]\", MUTATE(), 0, 1)\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@MUTATE\n#FUNCTIONS\nRESULT = XML_REMOVENODE_BYNAME(\"doc\", \"/root/item[1]\")\nRESULT = GETTIME()\nRETURNF \"changed\"\n",
    );
    let mut output = Vec::new();
    let mut restored = false;
    for _ in 0..10_000 {
        match vm.run(1_000) {
            VmEvent::HostRequest {
                id,
                request: HostRequest::Clock,
            } => {
                let bytes = rmp_serde::to_vec_named(&vm.snapshot()).unwrap();
                let snapshot = rmp_serde::from_slice(&bytes).unwrap();
                vm = Vm::restore(vm.program.clone(), snapshot)
                    .expect("restore captured XML mutation");
                vm.resume_host(
                    id,
                    HostResponse::Clock {
                        packed: 0,
                        text: String::new(),
                        milliseconds: 0,
                    },
                )
                .unwrap();
                restored = true;
            }
            VmEvent::OutputBatch { ops } => output.extend(ops),
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => break,
            event => panic!("unexpected event: {event:?}"),
        }
    }
    assert!(restored);
    assert_eq!(output, text_lines(&["1", "<root><item>b</item></root>"]));
}

#[test]
fn xml_unmodeled_selection_checks_mutation_after_restore() {
    for mutate in [false, true] {
        let mutation = if mutate {
            "RESULT = XML_REMOVENODE_BYNAME(\"doc\", \"/root/item[1]\")"
        } else {
            ""
        };
        let source = format!(
            "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_SET_BYNAME(\"doc\", \"/root/item[1] | /root/item[2]\", VALUE(), 1, 1)\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n@VALUE\n#FUNCTIONS\n{mutation}\nRESULT = GETTIME()\nRETURNF \"changed\"\n"
        );
        let mut vm = vm(&source);
        let mut output = Vec::new();
        let mut restored = false;
        let mut fault = None;
        for _ in 0..10_000 {
            match vm.run(1_000) {
                VmEvent::HostRequest {
                    id,
                    request: HostRequest::Clock,
                } => {
                    let bytes = rmp_serde::to_vec_named(&vm.snapshot()).unwrap();
                    vm = Vm::restore(vm.program.clone(), rmp_serde::from_slice(&bytes).unwrap())
                        .unwrap();
                    vm.resume_host(
                        id,
                        HostResponse::Clock {
                            packed: 0,
                            text: String::new(),
                            milliseconds: 0,
                        },
                    )
                    .unwrap();
                    restored = true;
                }
                VmEvent::OutputBatch { ops } => output.extend(ops),
                VmEvent::Yield => {}
                VmEvent::Fault { fault: value } => {
                    fault = Some(value);
                    break;
                }
                VmEvent::Halt { .. } => break,
                event => panic!("{event:?}"),
            }
        }
        assert!(restored);
        if mutate {
            assert_eq!(fault.unwrap().code, "E_XML_REENTRANT");
        } else {
            assert!(fault.is_none());
            assert_eq!(
                output,
                text_lines(&["2", "<root><item>changed</item><item>changed</item></root>"])
            );
        }
    }
}

#[test]
fn xml_positional_selection_evaluates_suffix_after_mutation() {
    let mut vm = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/item[1]/text()\", 1, MUTATE())\nPRINTSL RESULTS:0\nRETURN\n@MUTATE\n#FUNCTION\nRESULT = XML_SET_BYNAME(\"doc\", \"/root/item[1]\", \"new\", 0, 1)\nRETURNF 1\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["1", "new"]));
}

#[test]
fn captured_namespace_projection_preserves_prefix_and_axis_order() {
    let mut vm = vm(
        "#DIM STYLE\n@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root xmlns:p='urn:p' xmlns:q='urn:q'><p:item/></root>\")\nSTYLE = 4\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/*[1]\", 1, STYLE)\nPRINTSL RESULTS:0\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/*[1]/namespace::*[1]\", 1, STYLE)\nPRINTSL RESULTS:0\nPRINTVL XML_REMOVEATTRIBUTE_BYNAME(\"doc\", \"/root/*[1]/namespace::*[1]\")\nPRINTSL XML_TOSTR(\"doc\")\nRETURN\n",
    );
    assert_eq!(
        run_output(&mut vm),
        text_lines(&[
            "1",
            "p:item",
            "1",
            "xmlns:q",
            "1",
            "<root xmlns:p=\"urn:p\"><p:item /></root>"
        ])
    );
}

#[test]
fn xml_get_limits_output_without_losing_match_count() {
    let mut vm = vm(
        "#DIMS OUT, 1\n@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/item\", OUT, 1)\nPRINTSL OUT:0\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/item\", 0, 3)\nRETURN\n",
    );
    assert_eq!(run_output(&mut vm), text_lines(&["2", "a", "2"]));
}

#[test]
fn table_getters_stop_when_as_id_removes_the_table() {
    for builtin in ["DT_CELL_GET", "DT_CELL_GETS", "DT_CELL_ISNULL"] {
        let result = if builtin == "DT_CELL_GETS" {
            "RESULTS"
        } else {
            "RESULT"
        };
        let source = format!(
            "#DIM HIT\n@SYSTEM_TITLE\nRESULT = DT_CREATE(\"db\")\n{result} = {builtin}(\"db\", ROW(), NAME(), DROP())\nRETURN\n@DROP\n#FUNCTION\nRESULT = DT_RELEASE(\"db\")\nRETURNF 0\n@ROW\n#FUNCTION\nHIT += 1\nRETURNF 0\n@NAME\n#FUNCTIONS\nHIT += 10\nRETURNF \"x\"\n"
        );
        let mut vm = vm(&source);
        let fault = loop {
            match vm.run(1_000) {
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                VmEvent::Fault { fault } => break fault,
                event => panic!("{builtin}: {event:?}"),
            }
        };
        assert_eq!(fault.code, "E_DT_TABLE", "{builtin}");
        let hit = vm.resolve_variable("HIT").unwrap();
        assert_eq!(
            vm.get_checked(hit, &[], Span::default()).unwrap(),
            Value::Int(0),
            "{builtin}"
        );
    }
}

#[test]
fn sprite_position_checks_x_before_evaluating_y() {
    for command in ["SPRITESETPOS", "SPRITEMOVE"] {
        for statement in [false, true] {
            for x in ["2147483648", "-2147483649"] {
                let call = if statement {
                    format!("{command} \"S\", {x}, TOUCH()")
                } else {
                    format!("RESULT = {command}(\"S\", {x}, TOUCH())")
                };
                let source = format!(
                    "#DIM HIT\n@SYSTEM_TITLE\n{call}\nRETURN\n@TOUCH\n#FUNCTION\nHIT += 1\nRETURNF 0\n"
                );
                let mut vm = vm(&source);
                let fault = loop {
                    match vm.run(1_000) {
                        VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                        VmEvent::HostRequest {
                            id,
                            request: HostRequest::SpriteCreated { .. },
                        } => {
                            vm.resume_host(
                                id,
                                HostResponse::SpriteCreated {
                                    value: 1,
                                    generation: 1,
                                },
                            )
                            .unwrap();
                        }
                        VmEvent::Fault { fault } => break fault,
                        event => panic!("{call}: {event:?}"),
                    }
                };
                assert_eq!(fault.code, "E_HOST_REQUEST", "{call}");
                let hit = vm.resolve_variable("HIT").unwrap();
                assert_eq!(
                    vm.get_checked(hit, &[], Span::default()).unwrap(),
                    Value::Int(0),
                    "{call}"
                );
            }
        }
    }
}

#[test]
fn xml_guard_allows_a_noop_mutation_attempt() {
    let mut runtime = vm(
        "@SYSTEM_TITLE\nRESULT = XML_DOCUMENT(\"doc\", \"<root><item>a</item><item>b</item></root>\")\nPRINTVL XML_GET_BYNAME(\"doc\", \"/root/item | /root/missing\", 1, NOOP())\nPRINTSL RESULTS:0\nRETURN\n@NOOP\n#FUNCTION\nRESULT = XML_SET_BYNAME(\"doc\", \"/root/item\", \"unused\", 0, 1)\nRETURNF 1\n",
    );
    let output = run_output(&mut runtime);
    assert_eq!(output, text_lines(&["2", "a"]));
}
