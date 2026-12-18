#![no_main]

use brera_codec::encode_packet;
use brera_core::{
    CompatibilityProfile, CompileSourceDescriptor, ProgramBundle, ProgramSource, Value,
};
use brera_wasm::{Runtime, WORKER_PROTOCOL_VERSION};
use libfuzzer_sys::fuzz_target;
use serde::Serialize;

#[derive(Serialize)]
struct Packet {
    protocol: u32,
    request: Request,
}

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Request {
    Load {
        bundle: Box<ProgramBundle>,
        data_files: Vec<DataFile>,
        cached_program: Option<Vec<u8>>,
    },
    LoadStreamed {
        bundle: Box<ProgramBundle>,
        sources: Vec<CompileSourceDescriptor>,
        data_files: Vec<DataFile>,
        cache_identity: Option<String>,
    },
    LoadArtifact {
        cache_identity: String,
        artifact: Vec<u8>,
    },
    ReloadStreamed {
        bundle: Box<ProgramBundle>,
        sources: Vec<CompileSourceDescriptor>,
        data_files: Vec<DataFile>,
        cache_identity: Option<String>,
    },
    ReloadArtifact {
        cache_identity: String,
        artifact: Vec<u8>,
    },
    ReloadCommit {
        transaction_id: u64,
    },
    ReloadFinalize {
        transaction_id: u64,
    },
    Artifact {
        cache_identity: String,
    },
    Run {
        budget: u32,
    },
    Input {
        generation: u64,
        value: Value,
        echo: bool,
        mouse_button: Option<i32>,
        modifiers: Option<i64>,
        map_color: Option<i64>,
        selected_text: Option<String>,
    },
    Timeout {
        generation: u64,
    },
    Inspect,
    Evaluate {
        expression: String,
    },
    Snapshot,
    Restore {
        data: Vec<u8>,
    },
    RestorePrepare {
        data: Vec<u8>,
    },
    RestoreCommit {
        transaction_id: u64,
    },
    RestoreFinalize {
        transaction_id: u64,
    },
    RestoreAbort {
        transaction_id: u64,
    },
    CompileSource {
        index: u32,
        text: String,
    },
    CompileAbort,
    Stop,
}

#[derive(Serialize)]
struct DataFile {
    path: String,
    text: String,
}

fn dispatch(runtime: &mut Runtime, request: Request) -> Vec<u8> {
    let packet = Packet {
        protocol: WORKER_PROTOCOL_VERSION,
        request,
    };
    runtime.dispatch(&encode_packet(&packet).unwrap())
}

fn field<'a>(value: &'a rmpv::Value, name: &str) -> Option<&'a rmpv::Value> {
    value
        .as_map()?
        .iter()
        .find(|(key, _)| key.as_str() == Some(name))
        .map(|(_, value)| value)
}

fn response(bytes: &[u8]) -> Option<rmpv::Value> {
    let mut input = bytes;
    rmpv::decode::read_value(&mut input).ok()
}

fn response_type(bytes: &[u8]) -> Option<String> {
    let response = response(bytes)?;
    field(&response, "type")?.as_str().map(str::to_owned)
}

fn response_is(bytes: &[u8], expected: &str) -> bool {
    response_type(bytes).as_deref() == Some(expected)
}

fn response_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    let response = response(bytes)?;
    field(&response, "data")?.as_slice().map(ToOwned::to_owned)
}

fn response_u64(bytes: &[u8], name: &str) -> Option<u64> {
    let response = response(bytes)?;
    field(&response, name)?.as_u64()
}

fn response_message(bytes: &[u8]) -> Option<String> {
    let response = response(bytes)?;
    field(&response, "message")?.as_str().map(str::to_owned)
}

fn response_error(bytes: &[u8], message: &str) -> bool {
    response_is(bytes, "error") && response_message(bytes).as_deref() == Some(message)
}

fn run_to_input(runtime: &mut Runtime, budget: u32) -> Option<u64> {
    for _ in 0..32 {
        let bytes = dispatch(runtime, Request::Run { budget });
        let response = response(&bytes)?;
        let event = field(&response, "event")?;
        match field(event, "type")?.as_str()? {
            "needInput" => return field(event, "generation")?.as_u64(),
            "halt" | "fault" => return None,
            _ => {}
        }
    }
    None
}

fn neutral_bundle() -> ProgramBundle {
    ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "main.erb".into(),
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    }
}

fn streamed_project(selector: u8) -> (ProgramBundle, Vec<CompileSourceDescriptor>, Vec<String>) {
    let value = u16::from(selector);
    let paths = ["header.erh", "main.erb"];
    let texts = vec![
        format!("#DEFINE FUZZ_VALUE {value}\n"),
        "@SYSTEM_TITLE\nVALUE = FUZZ_VALUE\nINPUT\nRETURN\n".into(),
    ];
    let sources = paths
        .iter()
        .copied()
        .zip(&texts)
        .map(|(path, text)| CompileSourceDescriptor {
            path: path.into(),
            layer: 0,
            bytes: text.len() as u64,
        })
        .collect();
    let bundle = ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: paths
            .iter()
            .copied()
            .zip(&texts)
            .map(|(path, text)| ProgramSource {
                path: path.into(),
                text: text.clone(),
                layer: 0,
            })
            .collect(),
        ..ProgramBundle::default()
    };
    (bundle, sources, texts)
}

fn complete_reload(runtime: &mut Runtime, prepared: &[u8]) -> bool {
    if !response_is(prepared, "reloadPrepared") {
        return false;
    }
    let Some(transaction_id) = response_u64(prepared, "transactionId") else {
        return false;
    };
    response_is(
        &dispatch(runtime, Request::ReloadCommit { transaction_id }),
        "reloadCommitted",
    ) && response_is(
        &dispatch(runtime, Request::ReloadFinalize { transaction_id }),
        "reloadFinalized",
    )
}

fn drive_streamed_compile(
    runtime: &mut Runtime,
    mut next: Vec<u8>,
    sources: &[String],
    reload: bool,
    abort: bool,
) -> bool {
    for _ in 0..16 {
        match response_type(&next).as_deref() {
            Some("compileSource") => {
                let Some(index) = response_u64(&next, "index") else {
                    return false;
                };
                let Some(source) = sources.get(index as usize) else {
                    return false;
                };
                if abort {
                    let aborted = dispatch(runtime, Request::CompileAbort);
                    if !response_error(&aborted, "compile aborted") {
                        return false;
                    }
                    let closed = dispatch(
                        runtime,
                        Request::CompileSource {
                            index: index as u32,
                            text: source.clone(),
                        },
                    );
                    return response_error(&closed, "streamed compile is not pending");
                }
                next = dispatch(
                    runtime,
                    Request::CompileSource {
                        index: index as u32,
                        text: source.clone(),
                    },
                );
            }
            Some("loaded") => return !reload,
            Some("reloadPrepared") => return reload && complete_reload(runtime, &next),
            _ => return false,
        }
    }
    false
}

fn exercise_streamed_loads(runtime: &mut Runtime, selector: u8, abort: bool) -> bool {
    let (materialized, sources, texts) = streamed_project(selector);
    let mut streamed = materialized.clone();
    streamed.sources.clear();
    let loaded = dispatch(
        runtime,
        Request::LoadStreamed {
            bundle: Box::new(streamed),
            sources,
            data_files: Vec::new(),
            cache_identity: Some("fuzz-stream".into()),
        },
    );
    if !drive_streamed_compile(runtime, loaded, &texts, false, abort) {
        return false;
    }
    if !abort && run_to_input(runtime, 10_000).is_none() {
        return false;
    }
    if abort {
        let loaded = dispatch(
            runtime,
            Request::Load {
                bundle: Box::new(materialized.clone()),
                data_files: Vec::new(),
                cached_program: None,
            },
        );
        if !response_is(&loaded, "loaded") || run_to_input(runtime, 10_000).is_none() {
            return false;
        }
    }

    let (_, sources, texts) = streamed_project(selector);
    let mut streamed = materialized;
    streamed.sources.clear();
    let reloaded = dispatch(
        runtime,
        Request::ReloadStreamed {
            bundle: Box::new(streamed),
            sources,
            data_files: Vec::new(),
            cache_identity: Some("fuzz-stream".into()),
        },
    );
    if !drive_streamed_compile(runtime, reloaded, &texts, true, abort) {
        return false;
    }
    run_to_input(runtime, 10_000).is_some()
}

fn exercise_artifact_loads(runtime: &mut Runtime) -> Option<Vec<u8>> {
    let artifact_response = dispatch(
        runtime,
        Request::Artifact {
            cache_identity: "fuzz-artifact".into(),
        },
    );
    let artifact = response_bytes(&artifact_response)?;
    if !response_is(&artifact_response, "bytes") {
        return None;
    }
    let loaded = dispatch(
        runtime,
        Request::LoadArtifact {
            cache_identity: "fuzz-artifact".into(),
            artifact: artifact.clone(),
        },
    );
    if !response_is(&loaded, "loaded") {
        return None;
    }
    if run_to_input(runtime, 10_000).is_none() {
        return None;
    }
    let reloaded = dispatch(
        runtime,
        Request::ReloadArtifact {
            cache_identity: "fuzz-artifact".into(),
            artifact: artifact.clone(),
        },
    );
    if !complete_reload(runtime, &reloaded) || run_to_input(runtime, 10_000).is_none() {
        return None;
    }
    Some(artifact)
}

fn exercise_restore_transaction(runtime: &mut Runtime, snapshot: &[u8]) -> bool {
    let prepared = dispatch(
        runtime,
        Request::RestorePrepare {
            data: snapshot.to_vec(),
        },
    );
    let Some(transaction_id) = response_u64(&prepared, "transactionId") else {
        return false;
    };
    let wrong_id = transaction_id.wrapping_add(1);
    if !response_error(
        &dispatch(
            runtime,
            Request::RestoreCommit {
                transaction_id: wrong_id,
            },
        ),
        "restore transaction id does not match",
    ) || !response_error(
        &dispatch(
            runtime,
            Request::RestoreFinalize {
                transaction_id: wrong_id,
            },
        ),
        "restore transaction id does not match",
    ) || !response_error(
        &dispatch(
            runtime,
            Request::RestoreAbort {
                transaction_id: wrong_id,
            },
        ),
        "restore transaction id does not match",
    ) || !response_is(
        &dispatch(runtime, Request::RestoreAbort { transaction_id }),
        "restoreAborted",
    ) {
        return false;
    }

    let prepared = dispatch(
        runtime,
        Request::RestorePrepare {
            data: snapshot.to_vec(),
        },
    );
    let Some(transaction_id) = response_u64(&prepared, "transactionId") else {
        return false;
    };
    if !response_is(
        &dispatch(runtime, Request::RestoreCommit { transaction_id }),
        "restoreCommitted",
    ) || !response_error(
        &dispatch(runtime, Request::RestoreCommit { transaction_id }),
        "restore transaction is already committed",
    ) || !response_error(
        &dispatch(
            runtime,
            Request::RestoreFinalize {
                transaction_id: transaction_id.wrapping_add(1),
            },
        ),
        "restore transaction id does not match",
    ) || !response_is(
        &dispatch(runtime, Request::RestoreAbort { transaction_id }),
        "restoreAborted",
    ) || run_to_input(runtime, 10_000).is_none()
    {
        return false;
    }

    let prepared = dispatch(
        runtime,
        Request::RestorePrepare {
            data: snapshot.to_vec(),
        },
    );
    let Some(transaction_id) = response_u64(&prepared, "transactionId") else {
        return false;
    };
    if !response_is(
        &dispatch(runtime, Request::RestoreCommit { transaction_id }),
        "restoreCommitted",
    ) || !response_error(
        &dispatch(
            runtime,
            Request::RestoreFinalize {
                transaction_id: transaction_id.wrapping_add(1),
            },
        ),
        "restore transaction id does not match",
    ) {
        return false;
    }
    response_is(
        &dispatch(runtime, Request::RestoreFinalize { transaction_id }),
        "restored",
    )
}

fn exercise_snapshot_restore(runtime: &mut Runtime, snapshot: &[u8]) -> bool {
    response_is(
        &dispatch(
            runtime,
            Request::Restore {
                data: snapshot.to_vec(),
            },
        ),
        "restored",
    )
}

fuzz_target!(|data: &[u8]| {
    let mut runtime = Runtime::new();
    let _ = runtime.dispatch(data);

    let text = String::from_utf8_lossy(&data[..data.len().min(16 * 1024)]);
    let selector = data.first().copied().unwrap_or(0);
    let string_input = selector & 8 != 0;
    let input = match (selector & 2 != 0, string_input) {
        (false, false) => "INPUT",
        (false, true) => "INPUTS",
        (true, false) => "TINPUT 25, 7",
        (true, true) => "TINPUTS 25, \"fallback\"",
    };
    dispatch(
        &mut runtime,
        Request::Load {
            bundle: Box::new(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "FUZZ.ERB".into(),
                    text: format!(
                        "@SYSTEM_TITLE\n#DIM VALUE\nVALUE = 1\nPRINTVL VALUE\n{input}\nRETURN\n; {text}"
                    ),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            }),
            data_files: Vec::new(),
            cached_program: None,
        },
    );

    let generation = data
        .get(..8)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0);
    let budget = data
        .get(8..12)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(1)
        .clamp(1, 10_000);
    let observed_generation = run_to_input(&mut runtime, budget);
    let generation = if selector & 1 == 0 {
        observed_generation.unwrap_or(generation)
    } else {
        generation
    };
    if selector & 4 != 0 {
        dispatch(&mut runtime, Request::Timeout { generation });
    }
    dispatch(
        &mut runtime,
        Request::Input {
            generation,
            value: if string_input {
                Value::String(text.chars().take(256).collect::<String>())
            } else {
                Value::Int(i64::from(selector))
            },
            echo: selector & 16 == 0,
            mouse_button: None,
            modifiers: None,
            map_color: None,
            selected_text: None,
        },
    );
    dispatch(&mut runtime, Request::Timeout { generation });
    dispatch(&mut runtime, Request::Run { budget });
    dispatch(
        &mut runtime,
        Request::Evaluate {
            expression: text.chars().take(256).collect(),
        },
    );
    dispatch(&mut runtime, Request::Inspect);
    dispatch(&mut runtime, Request::Snapshot);
    dispatch(
        &mut runtime,
        Request::Restore {
            data: data.iter().copied().take(4096).collect(),
        },
    );

    let loaded = dispatch(
        &mut runtime,
        Request::Load {
            bundle: Box::new(neutral_bundle()),
            data_files: Vec::new(),
            cached_program: None,
        },
    );
    if response_is(&loaded, "loaded") {
        assert!(run_to_input(&mut runtime, 10_000).is_some());
        let abort_stream = selector & 32 != 0;
        assert!(exercise_streamed_loads(
            &mut runtime,
            selector,
            abort_stream
        ));
        let artifact = exercise_artifact_loads(&mut runtime).expect("valid artifact load");
        assert!(!artifact.is_empty());
        let snapshot = dispatch(&mut runtime, Request::Snapshot);
        let snapshot = response_bytes(&snapshot).expect("valid snapshot response");
        assert!(!snapshot.is_empty());
        assert!(exercise_snapshot_restore(&mut runtime, &snapshot));
        assert!(exercise_restore_transaction(&mut runtime, &snapshot));
    } else {
        panic!("neutral worker protocol load failed");
    }
    dispatch(&mut runtime, Request::Stop);
});
