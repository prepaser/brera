use std::{collections::HashMap, fs, path::Path};

use brera_core::{
    CompatibilityProfile, ProgramBundle, ProgramSource, ProjectConfig, TextBoxCommand,
    compile_bundle,
};
use brera_vm::{
    HostRequest, HostResponse, InputKind, OutputOp, PrimitiveInput, SaveDocument,
    Value as RuntimeValue, Vm, VmEvent,
};
use serde_json::Value as JsonValue;

#[test]
fn builtin_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance/builtins");
    let mut paths = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    assert!(!paths.is_empty());
    let registry: JsonValue = serde_json::from_slice(
        &fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/builtins.json")).unwrap(),
    )
    .unwrap();
    let mut normal_fixtures = HashMap::new();
    for builtin in registry["builtins"].as_array().unwrap() {
        if builtin["implementation"] != "supported" {
            continue;
        }
        let name = builtin["name"].as_str().unwrap();
        let normal = builtin["conformance"]["normal"].as_array().unwrap();
        assert!(!normal.is_empty(), "{name}: no executable normal fixture");
        for entry in normal {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(entry.as_str().unwrap());
            assert!(
                paths.contains(&path),
                "{name}: missing fixture {}",
                path.display()
            );
            let fixture = normal_fixtures.entry(path.clone()).or_insert_with(|| {
                serde_json::from_slice::<JsonValue>(&fs::read(&path).unwrap()).unwrap()
            });
            let owns_fixture = fixture["builtin"] == name
                || fixture["builtins"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|value| value == name));
            assert!(
                fixture["kind"] == "normal" && owns_fixture,
                "{name}: invalid normal fixture {}",
                path.display()
            );
            assert!(
                fixture["output"].is_string()
                    || (builtin["termination"] == "fault" && fixture["fault"].is_string()),
                "{name}: normal fixture does not exercise execution: {}",
                path.display()
            );
        }
    }
    let mut failures = Vec::new();
    for path in paths {
        if std::panic::catch_unwind(|| {
            let fixture = normal_fixtures
                .get(&path)
                .cloned()
                .unwrap_or_else(|| serde_json::from_slice(&fs::read(&path).unwrap()).unwrap());
            run_fixture(&path, &fixture);
        })
        .is_err()
        {
            failures.push(path);
        }
    }
    assert!(failures.is_empty(), "failed fixtures: {failures:?}");
}

#[test]
fn quit_fixture_rejects_a_halt_event() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/conformance/builtins/quit-normal.json");
    let fixture: JsonValue = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_panics_with(
        || {
            run_fixture_with(&path, &fixture, |event| match event {
                VmEvent::Quit { .. } => VmEvent::Halt { result: 0 },
                event => event,
            });
        },
        "expected quit, got halt",
    );
}

#[test]
fn diagnostic_fixture_rejects_unrelated_errors() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/conformance/builtins/html-escape-error.json");
    let fixture: JsonValue = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for source in [
        "@SYSTEM_TITLE\nPRINTL ok\nRETURN\n@UNRELATED\nPRINTVL ABS()\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTSL HTML_ESCAPE(\"ok\")\nRETURN\n@UNRELATED\nPRINTSL HTML_ESCAPE()\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTSL HTML_ESCAPE(\"ok\")\nPRINTVL ABS()\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTL \"HTML_ESCAPE()\"\nPRINTVL ABS()\nRETURN\n",
        "@SYSTEM_TITLE\nPRINTSL HTML_ESCAPE(ABS())\nRETURN\n",
    ] {
        let mut changed = fixture.clone();
        changed["source"] = source.into();
        assert_panics_with(
            || run_fixture(&path, &changed),
            "expected E_BUILTIN_ARITY at the fixture subject",
        );
    }
}

#[test]
fn fault_fixture_rejects_wrong_pre_fault_output() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/conformance/builtins/tostr-error.json");
    let mut fixture: JsonValue = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    fixture["preFaultOutput"] = "wrong\n".into();
    assert_panics_with(|| run_fixture(&path, &fixture), "output before fault");
}

fn assert_panics_with(action: impl FnOnce() + std::panic::UnwindSafe, message: &str) {
    let error = std::panic::catch_unwind(action).expect_err("fixture unexpectedly passed");
    let actual = error
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| error.downcast_ref::<&str>().copied())
        .unwrap_or("");
    assert!(actual.contains(message), "unexpected panic: {actual}");
}

fn run_fixture(path: &Path, fixture: &JsonValue) {
    run_fixture_with(path, fixture, |event| event);
}

fn run_fixture_with(
    path: &Path,
    fixture: &JsonValue,
    mut transform: impl FnMut(VmEvent) -> VmEvent,
) {
    let pre_fault_output = fixture
        .get("preFaultOutput")
        .map(|value| value.as_str().expect("preFaultOutput must be a string"));
    assert!(
        pre_fault_output.is_none() || fixture["fault"].is_string(),
        "{}: preFaultOutput requires a fault",
        path.display()
    );
    let sources = fixture.get("sources").map_or_else(
        || {
            vec![ProgramSource {
                path: path.file_name().unwrap().to_string_lossy().into_owned(),
                text: fixture["source"].as_str().unwrap().into(),
                layer: 0,
            }]
        },
        |value| serde_json::from_value(value.clone()).unwrap(),
    );
    let mut bundle = ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources,
        ..ProgramBundle::default()
    };
    bundle.debug_mode = fixture["debugMode"].as_bool().unwrap_or(false);
    bundle.gamebase_version_defined = fixture["gamebaseVersionDefined"].as_bool().unwrap_or(false);
    if let Some(value) = fixture.get("projectConfig") {
        let mut config = serde_json::to_value(ProjectConfig::default()).unwrap();
        merge_object(&mut config, value);
        bundle.project_config = Some(serde_json::from_value(config).unwrap());
    }
    if let Some(value) = fixture.get("initialVariables") {
        bundle.initial_variables = serde_json::from_value(value.clone()).unwrap();
    }
    if let Some(value) = fixture.get("characterTemplates") {
        bundle.character_templates = serde_json::from_value(value.clone()).unwrap();
    }
    if let Some(value) = fixture.get("indexNames") {
        bundle.index_names = serde_json::from_value(value.clone()).unwrap();
    }
    if let Some(value) = fixture.get("extendedData") {
        bundle.extended_data = serde_json::from_value(value.clone()).unwrap();
    }
    if let Some(value) = fixture.get("translations") {
        bundle.translations = serde_json::from_value(value.clone()).unwrap();
    }
    let diagnostic_sources = fixture.get("diagnostic").map(|_| bundle.sources.clone());
    let program = compile_bundle(bundle);
    let mut program = match program {
        Ok(program) => {
            if let Some(expected) = fixture["diagnostic"].as_str() {
                let sources = diagnostic_sources.as_deref().expect("diagnostic sources");
                assert!(
                    program.skipped_functions.iter().any(|function| {
                        function.diagnostics.iter().any(|diagnostic| {
                            diagnostic.code == expected
                                && diagnostic_matches(
                                    fixture,
                                    sources,
                                    diagnostic,
                                    Some(&function.name),
                                )
                        })
                    }),
                    "{}: expected {expected} at the fixture subject: {:?}",
                    path.display(),
                    program.skipped_functions
                );
                return;
            }
            assert_builtin_usage(path, fixture, &program);
            program
        }
        Err(diagnostics) => {
            let expected = fixture["diagnostic"].as_str();
            assert!(
                expected.is_some_and(|code| diagnostics.iter().any(|item| item.code == code
                    && diagnostic_matches(
                        fixture,
                        diagnostic_sources.as_deref().expect("diagnostic sources"),
                        item,
                        None
                    ))),
                "{}: unexpected diagnostics {diagnostics:?}",
                path.display()
            );
            return;
        }
    };
    if let Some(entry) = fixture.get("entry").and_then(JsonValue::as_str) {
        program.entry = Some(
            program
                .functions
                .iter()
                .find(|function| function.name.eq_ignore_ascii_case(entry))
                .unwrap_or_else(|| panic!("{}: missing fixture entry {entry}", path.display()))
                .id,
        );
    }
    let skipped_functions = program.skipped_functions.clone();
    let mut vm = Vm::new_without_load_label(program);
    let mut output = String::new();
    let mut island_output = String::new();
    let mut control_ops = Vec::new();
    let inputs = fixture["inputs"].as_array();
    let mut input_index = 0;
    let hosts = fixture["hosts"].as_array();
    let mut host_index = 0;
    let mut implicit_time_point = 0;
    for _ in 0..100 {
        match transform(vm.run(10_000)) {
            VmEvent::OutputBatch { ops } => {
                for op in ops {
                    match &op {
                        OutputOp::HtmlIsland { ops } => {
                            let start = island_output.len();
                            append_visible_output(&mut island_output, ops);
                            if island_output.len() > start && !island_output.ends_with('\n') {
                                island_output.push('\n');
                            }
                        }
                        OutputOp::HtmlIslandClear => island_output.clear(),
                        _ => {}
                    }
                    if matches!(
                        op,
                        OutputOp::Clear { .. }
                            | OutputOp::Redraw { .. }
                            | OutputOp::Rule { .. }
                            | OutputOp::Reuse { .. }
                            | OutputOp::Tooltip { .. }
                            | OutputOp::DebugText { .. }
                            | OutputOp::DebugNewline
                            | OutputOp::DebugClear
                    ) {
                        control_ops.push(serde_json::to_value(&op).unwrap());
                    }
                    match op {
                        OutputOp::Text { text } | OutputOp::PlainText { text } => {
                            output.push_str(&text.to_string_lossy());
                        }
                        OutputOp::SingleLine { text } => {
                            output.push_str(&text.to_string_lossy());
                            output.push('\n');
                        }
                        OutputOp::Button { label, .. }
                            if fixture["includeButtonLabels"].as_bool().unwrap_or(false) =>
                        {
                            output.push_str(&label.to_string_lossy());
                        }
                        OutputOp::Division { ops, .. } => append_visible_output_with_buttons(
                            &mut output,
                            &ops,
                            fixture["includeButtonLabels"].as_bool().unwrap_or(false),
                        ),
                        OutputOp::Newline => output.push('\n'),
                        _ => {}
                    }
                }
            }
            VmEvent::Yield => {}
            VmEvent::DebugPause { .. } => {
                panic!("{}: unexpected debugger pause", path.display());
            }
            VmEvent::Halt { .. } => {
                assert!(
                    fixture["quit"].is_null(),
                    "{}: expected quit, got halt",
                    path.display()
                );
                assert_eq!(
                    inputs.map_or(0, Vec::len),
                    input_index,
                    "{}: unused input fixtures",
                    path.display()
                );
                assert_eq!(
                    hosts.map_or(0, Vec::len),
                    host_index,
                    "{}: unused host fixtures",
                    path.display()
                );
                assert_eq!(
                    fixture["output"].as_str(),
                    Some(output.as_str()),
                    "{}",
                    path.display()
                );
                if let Some(expected) = fixture["islandOutput"].as_str() {
                    assert_eq!(
                        expected,
                        island_output,
                        "{}: HTML island output",
                        path.display()
                    );
                }
                assert_control_ops(path, fixture, &control_ops);
                assert_approximations(path, fixture, &vm);
                return;
            }
            VmEvent::Quit { restart, confirm } => {
                assert_eq!(
                    fixture["quit"]["restart"].as_bool(),
                    Some(restart),
                    "{}: restart flag",
                    path.display()
                );
                assert_eq!(
                    fixture["quit"]["confirm"].as_bool(),
                    Some(confirm),
                    "{}: confirmation flag",
                    path.display()
                );
                assert_eq!(
                    inputs.map_or(0, Vec::len),
                    input_index,
                    "{}: unused input fixtures",
                    path.display()
                );
                assert_eq!(
                    hosts.map_or(0, Vec::len),
                    host_index,
                    "{}: unused host fixtures",
                    path.display()
                );
                assert_eq!(
                    fixture["output"].as_str(),
                    Some(output.as_str()),
                    "{}",
                    path.display()
                );
                assert!(
                    matches!(vm.run(10_000), VmEvent::Halt { .. }),
                    "{}: VM resumed after quit",
                    path.display()
                );
                assert_control_ops(path, fixture, &control_ops);
                assert_approximations(path, fixture, &vm);
                return;
            }
            VmEvent::Fault { fault } => {
                if let Some(expected) = pre_fault_output {
                    assert_eq!(expected, output, "{}: output before fault", path.display());
                }
                assert_eq!(
                    inputs.map_or(0, Vec::len),
                    input_index,
                    "{}: unused input fixtures",
                    path.display()
                );
                assert_eq!(
                    hosts.map_or(0, Vec::len),
                    host_index,
                    "{}: unused host fixtures",
                    path.display()
                );
                assert_eq!(
                    fixture["fault"].as_str(),
                    Some(fault.code.as_str()),
                    "{}: {}",
                    path.display(),
                    fault.message
                );
                assert_control_ops(path, fixture, &control_ops);
                assert_approximations(path, fixture, &vm);
                if let Some(message) = fixture["faultMessage"].as_str() {
                    assert_eq!(
                        message,
                        fault.message.as_ref(),
                        "{}: fault message",
                        path.display()
                    );
                }
                return;
            }
            VmEvent::NeedInput {
                kind,
                one,
                generation,
                timeout_ms,
                display_time_remain,
                timeout_message,
                animation_interval_ms,
                can_click,
                accept_buttons,
                accept_input,
                stop_messkip: _,
                input_site: _,
            } => {
                let input = inputs
                    .and_then(|values| values.get(input_index))
                    .unwrap_or_else(|| {
                        panic!(
                            "{}: unexpected input event; skipped functions: {skipped_functions:?}",
                            path.display()
                        );
                    });
                input_index += 1;
                assert_input_event(
                    path,
                    input,
                    InputEvent {
                        kind,
                        one,
                        timeout_ms,
                        display_time_remain,
                        timeout_message: timeout_message.as_deref(),
                        animation_interval_ms,
                        can_click,
                        accept_buttons,
                        accept_input,
                    },
                );
                if input["action"].as_str() == Some("finish") {
                    assert_eq!(
                        inputs.map_or(0, Vec::len),
                        input_index,
                        "{}: unused input fixtures",
                        path.display()
                    );
                    assert_eq!(
                        hosts.map_or(0, Vec::len),
                        host_index,
                        "{}: unused host fixtures",
                        path.display()
                    );
                    assert_eq!(
                        fixture["output"].as_str(),
                        Some(output.as_str()),
                        "{}",
                        path.display()
                    );
                    assert_control_ops(path, fixture, &control_ops);
                    assert_approximations(path, fixture, &vm);
                    return;
                }
                match input["action"].as_str().unwrap_or("input") {
                    "input" => {
                        let result = vm.resume_input(generation, runtime_value(&input["value"]));
                        if let Some(code) = input["error"].as_str() {
                            assert_eq!(
                                result.as_ref().err().map(|fault| fault.code.as_str()),
                                Some(code),
                                "{}: input error",
                                path.display()
                            );
                        } else {
                            result.unwrap_or_else(|fault| {
                                panic!("{}: input failed: {}", path.display(), fault.message);
                            });
                        }
                    }
                    "timeout" => vm.resume_timeout(generation).unwrap_or_else(|fault| {
                        panic!("{}: timeout failed: {}", path.display(), fault.message);
                    }),
                    "primitive" => vm
                        .resume_primitive_input(
                            generation,
                            PrimitiveInput {
                                event_type: json_i32(input, "eventType"),
                                value: json_i32(input, "value"),
                                x: json_i32(input, "x"),
                                y: json_i32(input, "y"),
                                map_color: json_i32(input, "mapColor"),
                                button_value: input["buttonValue"].as_i64().unwrap_or(0),
                                button_text: input["buttonText"].as_str().map(str::to_owned),
                            },
                        )
                        .unwrap_or_else(|fault| {
                            panic!(
                                "{}: primitive input failed: {}",
                                path.display(),
                                fault.message
                            );
                        }),
                    "finish" => unreachable!(),
                    action => panic!("{}: unknown input action {action}", path.display()),
                }
            }
            VmEvent::HostRequest { id, request } => {
                if request == HostRequest::TimePoint
                    && hosts
                        .and_then(|values| values.get(host_index))
                        .is_none_or(|host| host["kind"].as_str() != Some("timePoint"))
                {
                    implicit_time_point += 1;
                    if let Err(fault) = vm.resume_host(
                        id,
                        HostResponse::Integer {
                            value: implicit_time_point,
                        },
                    ) {
                        assert_eq!(
                            fixture["fault"].as_str(),
                            Some(fault.code.as_str()),
                            "{}: implicit TimePoint failed: {}",
                            path.display(),
                            fault.message
                        );
                        assert_eq!(
                            hosts.map_or(0, Vec::len),
                            host_index,
                            "{}: unused host fixtures",
                            path.display()
                        );
                        return;
                    }
                    continue;
                }
                let host = hosts
                    .and_then(|values| values.get(host_index))
                    .unwrap_or_else(|| panic!("{}: unexpected host request", path.display()));
                host_index += 1;
                assert_host_request(path, host, &request);
                if let Err(fault) = vm.resume_host(id, host_response(host)) {
                    assert_eq!(
                        fixture["fault"].as_str(),
                        Some(fault.code.as_str()),
                        "{}: host response failed: {}",
                        path.display(),
                        fault.message
                    );
                    assert_eq!(
                        hosts.map_or(0, Vec::len),
                        host_index,
                        "{}: unused host fixtures",
                        path.display()
                    );
                    return;
                }
            }
        }
    }
    panic!("{}: fixture did not terminate", path.display());
}

fn diagnostic_matches(
    fixture: &JsonValue,
    sources: &[ProgramSource],
    diagnostic: &brera_core::Diagnostic,
    skipped_function: Option<&str>,
) -> bool {
    let expected_function = fixture_string(fixture, "diagnosticFunction").unwrap_or("SYSTEM_TITLE");
    if skipped_function.is_some_and(|name| !name.eq_ignore_ascii_case(expected_function)) {
        return false;
    }
    let Some(source) = sources.get(diagnostic.span.source as usize) else {
        return false;
    };
    let Some(index) = diagnostic
        .span
        .line
        .checked_sub(1)
        .map(|line| line as usize)
    else {
        return false;
    };
    let lines = source.text.lines().collect::<Vec<_>>();
    let Some(line) = lines.get(index) else {
        return false;
    };
    let Some((header, name)) =
        lines[..=index]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, line)| {
                let name = line.trim_start().strip_prefix('@')?.trim_start();
                let end = name
                    .find(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ','))
                    .unwrap_or(name.len());
                Some((index, &name[..end]))
            })
    else {
        return false;
    };
    if !name.eq_ignore_ascii_case(expected_function) {
        return false;
    }
    let mut subjects = if let Some(subject) = fixture_string(fixture, "builtin") {
        vec![subject]
    } else {
        fixture["builtins"]
            .as_array()
            .expect("builtin subjects")
            .iter()
            .map(|name| name.as_str().expect("builtin name"))
            .collect()
    };
    if matches!(
        diagnostic.code.as_str(),
        "E_BUILTIN_ARITY" | "E_BUILTIN_TYPE"
    ) {
        let Some(actual_subject) = diagnostic.message.split_whitespace().next() else {
            return false;
        };
        subjects.retain(|name| name.eq_ignore_ascii_case(actual_subject));
    }
    if subjects.is_empty() {
        return false;
    }
    if let Some(statement) = fixture_string(fixture, "diagnosticStatement") {
        if line.trim() != statement {
            return false;
        }
        if diagnostic.code == "E_UNKNOWN_COMMAND" {
            let command = line.split_whitespace().next().unwrap_or("");
            return subjects.iter().any(|name| {
                command
                    .to_ascii_uppercase()
                    .starts_with(&name.to_ascii_uppercase())
            });
        }
        if subjects.contains(&"SET") && line.contains("'=") {
            return true;
        }
        return lines[header + 1..=index]
            .iter()
            .any(|line| has_subject(line, &subjects));
    }
    has_subject(line, &subjects)
}

fn fixture_string<'a>(fixture: &'a JsonValue, name: &str) -> Option<&'a str> {
    fixture.get(name).map(|value| {
        value
            .as_str()
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| panic!("invalid {name}"))
    })
}

fn has_subject(line: &str, subjects: &[&str]) -> bool {
    let mut chars = line.char_indices().peekable();
    let mut quote = None;
    let mut escaped = false;
    while let Some((start, ch)) = chars.next() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        if ch == ';' {
            break;
        }
        if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            continue;
        }
        if !ch.is_alphanumeric() && ch != '_' {
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some(&(index, next)) = chars.peek() {
            if !next.is_alphanumeric() && next != '_' {
                break;
            }
            chars.next();
            end = index + next.len_utf8();
        }
        if subjects
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&line[start..end]))
            && (line[..start].trim().is_empty() || line[end..].trim_start().starts_with('('))
        {
            return true;
        }
    }
    false
}

fn assert_builtin_usage(path: &Path, fixture: &JsonValue, program: &brera_core::Program) {
    if let Some(name) = fixture.get("builtin").and_then(JsonValue::as_str) {
        let spec = brera_core::builtin(name)
            .unwrap_or_else(|| panic!("{}: unknown fixture builtin {name}", path.display()));
        assert!(
            program.builtin_usage.contains(&spec.id),
            "{}: fixture claims {name} without compiling it",
            path.display()
        );
        return;
    }
    let Some(names) = fixture.get("builtins").and_then(JsonValue::as_array) else {
        return;
    };
    let missing = names
        .iter()
        .filter_map(JsonValue::as_str)
        .filter(|name| {
            brera_core::builtin(name).is_none_or(|spec| !program.builtin_usage.contains(&spec.id))
        })
        .collect::<Vec<_>>();
    assert!(
        missing.is_empty(),
        "{}: fixture claims uncompiled builtins: {}",
        path.display(),
        missing.join(", ")
    );
}

fn append_visible_output(output: &mut String, ops: &[OutputOp]) {
    append_visible_output_with_buttons(output, ops, true);
}

fn append_visible_output_with_buttons(
    output: &mut String,
    ops: &[OutputOp],
    include_buttons: bool,
) {
    for op in ops {
        match op {
            OutputOp::Text { text }
            | OutputOp::PlainText { text }
            | OutputOp::SingleLine { text } => output.push_str(&text.to_string_lossy()),
            OutputOp::Button { label, .. } if include_buttons => {
                output.push_str(&label.to_string_lossy());
            }
            OutputOp::Division { ops, .. } => {
                append_visible_output_with_buttons(output, ops, include_buttons);
            }
            OutputOp::Newline => output.push('\n'),
            _ => {}
        }
    }
}

fn assert_control_ops(path: &Path, fixture: &JsonValue, actual: &[JsonValue]) {
    if let Some(expected) = fixture["controlOps"].as_array() {
        assert_eq!(expected, actual, "{}: control output ops", path.display());
    }
}

fn assert_approximations(path: &Path, fixture: &JsonValue, vm: &Vm) {
    let Some(expected) = fixture["approximations"].as_array() else {
        return;
    };
    let actual = vm.inspect_approximations();
    assert_eq!(
        expected.len(),
        actual.len(),
        "{}: approximations; expected {} events, actual {:?}",
        path.display(),
        expected.len(),
        actual
            .iter()
            .map(|event| format!("{}:{}:{}", event.builtin, event.reason, event.count))
            .collect::<Vec<_>>()
    );
    for (expected, actual) in expected.iter().zip(actual) {
        assert_eq!(expected["builtin"].as_str(), Some(actual.builtin.as_str()));
        assert_eq!(expected["reason"].as_str(), Some(actual.reason.as_str()));
        assert_eq!(expected["count"].as_u64(), Some(actual.count));
    }
}

struct InputEvent<'a> {
    kind: InputKind,
    one: bool,
    timeout_ms: Option<u32>,
    display_time_remain: bool,
    timeout_message: Option<&'a str>,
    animation_interval_ms: Option<u32>,
    can_click: bool,
    accept_buttons: bool,
    accept_input: bool,
}

fn assert_input_event(path: &Path, input: &JsonValue, actual: InputEvent<'_>) {
    let expect = &input["expect"];
    if expect.is_null() {
        return;
    }
    let actual_kind = match actual.kind {
        InputKind::Integer => "integer",
        InputKind::String => "string",
        InputKind::AnyValue => "anyValue",
        InputKind::EnterKey => "enterKey",
        InputKind::AnyKey => "anyKey",
        InputKind::PrimitiveMouseKey => "primitiveMouseKey",
    };
    assert_eq!(
        expect["kind"].as_str(),
        Some(actual_kind),
        "{}: input kind",
        path.display()
    );
    assert_optional_bool(path, expect, "one", actual.one);
    assert_optional_bool(
        path,
        expect,
        "displayTimeRemain",
        actual.display_time_remain,
    );
    assert_optional_bool(path, expect, "canClick", actual.can_click);
    assert_optional_bool(path, expect, "acceptButtons", actual.accept_buttons);
    assert_optional_bool(path, expect, "acceptInput", actual.accept_input);
    if let Some(expected) = expect.get("timeoutMs") {
        assert_eq!(
            expected.as_u64(),
            actual.timeout_ms.map(u64::from),
            "{}: input timeout",
            path.display()
        );
    }
    if let Some(expected) = expect.get("timeoutMessage") {
        assert_eq!(
            expected.as_str(),
            actual.timeout_message,
            "{}: timeout message",
            path.display()
        );
    }
    if let Some(expected) = expect.get("animationIntervalMs") {
        assert_eq!(
            expected.as_u64(),
            actual.animation_interval_ms.map(u64::from),
            "{}: animation interval",
            path.display()
        );
    }
}

fn assert_optional_bool(path: &Path, value: &JsonValue, key: &str, actual: bool) {
    if let Some(expected) = value.get(key) {
        assert_eq!(
            expected.as_bool(),
            Some(actual),
            "{}: input {key}",
            path.display()
        );
    }
}

fn json_i32(value: &JsonValue, key: &str) -> i32 {
    i32::try_from(value[key].as_i64().unwrap_or(0)).expect("fixture primitive value must fit i32")
}

fn runtime_value(value: &JsonValue) -> RuntimeValue {
    if let Some(value) = value.as_i64() {
        RuntimeValue::Int(value)
    } else if let Some(value) = value.as_str() {
        RuntimeValue::String(value)
    } else if value.is_null() {
        RuntimeValue::Empty
    } else {
        panic!("fixture input value must be an integer, string, or null");
    }
}

fn assert_host_request(path: &Path, expected: &JsonValue, actual: &HostRequest) {
    match actual {
        HostRequest::MemoryUsage => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("memoryUsage"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::Clock => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("clock"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::TimePoint => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("timePoint"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::DisplayLine { index } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("displayLine"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["index"].as_i64(),
                Some(*index),
                "{}: display line index",
                path.display()
            );
        }
        HostRequest::HtmlDisplayLine { index } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("htmlDisplayLine"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["index"].as_i64(),
                Some(*index),
                "{}: HTML display line index",
                path.display()
            );
        }
        HostRequest::HtmlPopPrinting => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("htmlPopPrinting"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::HtmlLayout {
            html,
            operation,
            argument,
            ..
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("htmlLayout"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["html"].as_str(),
                Some(html.as_str()),
                "{}: HTML",
                path.display()
            );
            assert_eq!(
                expected["operation"],
                serde_json::to_value(operation).unwrap(),
                "{}: HTML layout operation",
                path.display()
            );
            assert_eq!(
                expected["argument"].as_i64(),
                Some(*argument),
                "{}: HTML layout argument",
                path.display()
            );
        }
        HostRequest::LineString { pattern } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("lineString"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["pattern"].as_str(),
                Some(pattern.as_str()),
                "{}: line string pattern",
                path.display()
            );
        }
        HostRequest::KeyState {
            key_code,
            triggered,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("keyState"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["keyCode"].as_i64(),
                Some(i64::from(*key_code)),
                "{}: virtual key code",
                path.display()
            );
            assert_eq!(
                expected["triggered"].as_bool(),
                Some(*triggered),
                "{}: triggered flag",
                path.display()
            );
        }
        HostRequest::MousePosition { dimension } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("mousePosition"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["dimension"].as_str(),
                Some(dimension.as_str()),
                "{}: mouse position dimension",
                path.display()
            );
        }
        HostRequest::HoveredButton => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("hoveredButton"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::TextBox { command, text } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("textBox"),
                "{}: host request kind",
                path.display()
            );
            let command = match command {
                TextBoxCommand::Get => "get",
                TextBoxCommand::Set => "set",
                TextBoxCommand::Clear => "clear",
            };
            assert_eq!(
                expected["command"].as_str(),
                Some(command),
                "{}: text box command",
                path.display()
            );
            assert_eq!(
                expected.get("text").and_then(JsonValue::as_str),
                text.as_deref(),
                "{}: text box value",
                path.display()
            );
        }
        HostRequest::TextBoxPosition { x, y, width } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("textBoxPosition"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected.get("x").and_then(JsonValue::as_i64),
                x.map(i64::from),
                "{}: text box x",
                path.display()
            );
            assert_eq!(
                expected.get("y").and_then(JsonValue::as_i64),
                y.map(i64::from),
                "{}: text box y",
                path.display()
            );
            assert_eq!(
                expected.get("width").and_then(JsonValue::as_i64),
                width.map(i64::from),
                "{}: text box width",
                path.display()
            );
        }
        HostRequest::ReadFile { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("readFile"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: file path",
                path.display()
            );
        }
        HostRequest::DirectoryExists { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("directoryExists"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: directory path",
                path.display()
            );
        }
        HostRequest::ListFiles {
            path: actual_path,
            recursive,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("listFiles"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: directory path",
                path.display()
            );
            assert_eq!(
                expected["recursive"].as_bool(),
                Some(*recursive),
                "{}: recursive listing flag",
                path.display()
            );
        }
        HostRequest::FileExists { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("fileExists"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: file path",
                path.display()
            );
        }
        HostRequest::WriteFile {
            path: actual_path,
            data,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("writeFile"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: file path",
                path.display()
            );
            if let Some(expected_data) = expected.get("data").and_then(JsonValue::as_str) {
                let mut expected_bytes = Vec::new();
                if expected["encoding"].as_str() == Some("utf8Bom") {
                    expected_bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
                }
                expected_bytes.extend_from_slice(expected_data.as_bytes());
                assert_eq!(
                    expected_bytes.as_slice(),
                    data,
                    "{}: file data",
                    path.display()
                );
            }
        }
        HostRequest::OutputLog {
            path: actual_path,
            hide_info,
            title,
            version,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("outputLog"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: output log path",
                path.display()
            );
            assert_eq!(
                expected["hideInfo"].as_bool(),
                Some(*hide_info),
                "{}: output log hideInfo",
                path.display()
            );
            assert_eq!(
                expected["title"].as_str(),
                Some(title.as_str()),
                "{}: output log title",
                path.display()
            );
            assert_eq!(
                expected["version"].as_str(),
                Some(version.as_str()),
                "{}: output log version",
                path.display()
            );
        }
        HostRequest::DeleteFile { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("deleteFile"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: file path",
                path.display()
            );
        }
        HostRequest::Timer { milliseconds } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("timer"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["milliseconds"].as_u64(),
                Some(u64::from(*milliseconds)),
                "{}: timer duration",
                path.display()
            );
        }
        HostRequest::UpdateCheck { url, version } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("updateCheck"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["url"].as_str(),
                Some(url.as_str()),
                "{}: update URL",
                path.display()
            );
            assert_eq!(
                expected["version"].as_str(),
                Some(version.as_str()),
                "{}: current version",
                path.display()
            );
        }
        HostRequest::WriteSaveData {
            path: actual_path,
            document,
            ..
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("writeSaveData"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: save path",
                path.display()
            );
            if let Some(description) = expected.get("description") {
                assert_eq!(
                    description.as_str(),
                    Some(document.description.as_str()),
                    "{}: save description",
                    path.display()
                );
            }
            if let Some(variable) = expected.get("variable").and_then(JsonValue::as_str) {
                assert!(
                    document.variables.iter().any(|entry| entry.key == variable),
                    "{}: missing save variable {variable}",
                    path.display()
                );
            }
            if let Some(variable) = expected.get("absentVariable").and_then(JsonValue::as_str) {
                assert!(
                    document.variables.iter().all(|entry| entry.key != variable),
                    "{}: unexpected data variable {variable}",
                    path.display()
                );
            }
            if let Some(count) = expected.get("characterCount").and_then(JsonValue::as_u64) {
                assert_eq!(
                    document.characters.len() as u64,
                    count,
                    "{}: character count",
                    path.display()
                );
            }
            if let Some(variable) = expected
                .get("characterVariable")
                .and_then(JsonValue::as_str)
            {
                assert!(
                    document
                        .characters
                        .iter()
                        .all(|entries| entries.iter().any(|entry| entry.key == variable)),
                    "{}: missing character variable {variable}",
                    path.display()
                );
            }
        }
        HostRequest::ReadSaveHeader {
            path: actual_path, ..
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("readSaveHeader"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: save path",
                path.display()
            );
        }
        HostRequest::ReadSaveData { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("readSaveData"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: save path",
                path.display()
            );
        }
        HostRequest::ReadGlobalData { path: actual_path } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("readGlobalData"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: global save path",
                path.display()
            );
        }
        HostRequest::ReadDataFile {
            path: actual_path,
            file_type,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("readDataFile"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: data path",
                path.display()
            );
            assert_eq!(
                expected["fileType"].as_u64(),
                Some(u64::from(*file_type)),
                "{}: data file type",
                path.display()
            );
        }
        HostRequest::WriteDataFile {
            path: actual_path,
            file_type,
            document,
            ..
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("writeDataFile"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["path"].as_str(),
                Some(actual_path.as_str()),
                "{}: data path",
                path.display()
            );
            assert_eq!(
                expected["fileType"].as_u64(),
                Some(u64::from(*file_type)),
                "{}: data file type",
                path.display()
            );
            if let Some(variable) = expected.get("variable").and_then(JsonValue::as_str) {
                assert!(
                    document.variables.iter().any(|entry| entry.key == variable),
                    "{}: missing data variable {variable}",
                    path.display()
                );
            }
        }
        HostRequest::ClientSize { dimension } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("clientSize"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["dimension"].as_str(),
                Some(dimension.as_str()),
                "{}: client size dimension",
                path.display()
            );
        }
        HostRequest::ActiveState => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("activeState"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::FontAvailable { name } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("fontAvailable"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["name"].as_str(),
                Some(name.as_str()),
                "{}: font name",
                path.display()
            );
        }
        HostRequest::SpriteCreated { name, .. } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("spriteCreated"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["name"].as_str(),
                Some(name.as_str()),
                "{}: sprite name",
                path.display()
            );
        }
        HostRequest::SpriteState { name, property } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("spriteState"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["name"].as_str(),
                Some(name.as_str()),
                "{}: sprite name",
                path.display()
            );
            assert_eq!(
                expected["property"].as_str(),
                Some(property.as_str()),
                "{}: sprite property",
                path.display()
            );
        }
        HostRequest::Audio {
            command,
            path: actual_path,
            value,
        } => {
            let actual_command = serde_json::to_value(command).unwrap();
            assert_eq!(
                expected["kind"].as_str(),
                Some("audio"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["command"].as_str(),
                actual_command.as_str(),
                "{}: audio command",
                path.display()
            );
            assert_eq!(
                expected.get("path").and_then(JsonValue::as_str),
                actual_path.as_deref(),
                "{}: audio path",
                path.display()
            );
            assert_eq!(
                expected.get("value").and_then(JsonValue::as_i64),
                *value,
                "{}: audio value",
                path.display()
            );
        }
        HostRequest::SetBackgroundImage {
            name,
            depth,
            opacity,
        } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("setBackgroundImage"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["name"].as_str(),
                Some(name.as_str()),
                "{}: background name",
                path.display()
            );
            assert_eq!(
                expected["depth"].as_i64(),
                Some(*depth),
                "{}: background depth",
                path.display()
            );
            assert_eq!(
                expected["opacity"].as_i64(),
                Some(*opacity),
                "{}: background opacity",
                path.display()
            );
        }
        HostRequest::RemoveBackgroundImage { name } => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("removeBackgroundImage"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["name"].as_str(),
                Some(name.as_str()),
                "{}: background name",
                path.display()
            );
        }
        HostRequest::ClearBackgroundImage => {
            assert_eq!(
                expected["kind"].as_str(),
                Some("clearBackgroundImage"),
                "{}: host request kind",
                path.display()
            );
        }
        HostRequest::Graphics {
            command, arguments, ..
        } => {
            let actual_command = serde_json::to_value(command).unwrap();
            assert_eq!(
                expected["kind"].as_str(),
                Some("graphics"),
                "{}: host request kind",
                path.display()
            );
            assert_eq!(
                expected["command"].as_str(),
                actual_command.as_str(),
                "{}: graphics command",
                path.display()
            );
            if let Some(expected_arguments) = expected.get("arguments") {
                assert_eq!(
                    expected_arguments,
                    &serde_json::to_value(arguments).unwrap(),
                    "{}: graphics arguments",
                    path.display()
                );
            }
        }
        HostRequest::AsyncStart { .. }
        | HostRequest::AsyncStatus { .. }
        | HostRequest::AsyncWait { .. }
        | HostRequest::AsyncCancel { .. }
        | HostRequest::AsyncRelease { .. }
        | HostRequest::AsyncError { .. } => {
            let actual = serde_json::to_value(actual).unwrap();
            assert_eq!(
                expected["kind"].as_str(),
                actual["kind"].as_str(),
                "{}: async host request kind",
                path.display()
            );
            assert_host_request_fields(path, expected, &actual);
        }
        HostRequest::SharedMemoryAvailable
        | HostRequest::SharedMemoryAllocate { .. }
        | HostRequest::SharedMemorySize { .. }
        | HostRequest::SharedMemoryFree { .. }
        | HostRequest::SharedMemoryRead { .. }
        | HostRequest::SharedMemoryWrite { .. }
        | HostRequest::SharedMemoryAdd { .. }
        | HostRequest::SharedMemoryCompareExchange { .. } => {
            let actual = serde_json::to_value(actual).unwrap();
            assert_eq!(
                expected["kind"].as_str(),
                actual["kind"].as_str(),
                "{}: shared memory host request kind",
                path.display()
            );
            assert_host_request_fields(path, expected, &actual);
        }
    }
}

fn assert_host_request_fields(path: &Path, expected: &JsonValue, actual: &JsonValue) {
    let Some(fields) = expected.as_object() else {
        return;
    };
    for (name, value) in fields {
        if matches!(name.as_str(), "kind" | "response") {
            continue;
        }
        assert_eq!(
            actual.get(name),
            Some(value),
            "{}: host request field {name}",
            path.display()
        );
    }
}

fn host_response(host: &JsonValue) -> HostResponse {
    let Some(response) = host.get("response") else {
        return HostResponse::Unit;
    };
    match response["type"].as_str() {
        Some("integer") => HostResponse::Integer {
            value: response["value"].as_i64().expect("integer host response"),
        },
        Some("integers") => HostResponse::Integers {
            values: response["values"]
                .as_array()
                .expect("integer vector host response")
                .iter()
                .map(|value| value.as_i64().expect("integer vector value"))
                .collect(),
        },
        Some("file") => HostResponse::File {
            data: response
                .get("data")
                .filter(|data| !data.is_null())
                .map(|data| file_bytes(data).into()),
        },
        Some("paths") => HostResponse::Paths {
            paths: response["paths"]
                .as_array()
                .expect("path list host response")
                .iter()
                .map(|path| path.as_str().expect("string path").into())
                .collect(),
            found: response["found"].as_bool().unwrap_or(true),
        },
        Some("clock") => HostResponse::Clock {
            packed: response["packed"].as_i64().expect("packed clock response"),
            text: response["text"]
                .as_str()
                .expect("text clock response")
                .into(),
            milliseconds: response["milliseconds"]
                .as_i64()
                .expect("millisecond clock response"),
        },
        Some("text") => HostResponse::Text {
            value: response["value"]
                .as_str()
                .expect("text host response")
                .into(),
        },
        Some("htmlLayout") => HostResponse::HtmlLayout {
            integer: response["integer"].as_i64().unwrap_or(0),
            strings: response["strings"]
                .as_array()
                .map_or_else(Vec::new, |strings| {
                    strings
                        .iter()
                        .map(|value| value.as_str().expect("HTML layout string").into())
                        .collect()
                }),
        },
        Some("asyncTask") => HostResponse::AsyncTask {
            status: i32::try_from(response["status"].as_i64().expect("async task status"))
                .expect("i32 async task status"),
            value: response
                .get("value")
                .filter(|value| !value.is_null())
                .map(|value| {
                    serde_json::from_value(value.clone()).expect("async task result value")
                }),
            error: response
                .get("error")
                .and_then(JsonValue::as_str)
                .map(str::to_owned),
            timed_out: response["timedOut"]
                .as_bool()
                .expect("async task timeout flag"),
        },
        Some("saveData") => HostResponse::SaveData {
            document: response
                .get("document")
                .filter(|document| !document.is_null())
                .map(|document| {
                    serde_json::from_value::<SaveDocument>(document.clone())
                        .expect("valid save document fixture")
                }),
        },
        Some("error") => HostResponse::Error {
            message: response["message"].as_str().unwrap_or_default().into(),
        },
        value => panic!("unknown fixture host response {value:?}"),
    }
}

fn file_bytes(value: &JsonValue) -> Vec<u8> {
    if let Some(value) = value.as_str() {
        return value.as_bytes().to_vec();
    }
    value
        .as_array()
        .expect("string or byte-array file data")
        .iter()
        .map(|byte| {
            u8::try_from(byte.as_u64().expect("numeric file byte")).expect("file byte in range")
        })
        .collect()
}

fn merge_object(target: &mut JsonValue, patch: &JsonValue) {
    let (Some(target), Some(patch)) = (target.as_object_mut(), patch.as_object()) else {
        *target = patch.clone();
        return;
    };
    for (key, value) in patch {
        target.insert(key.clone(), value.clone());
    }
}
