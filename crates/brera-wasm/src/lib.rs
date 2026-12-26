#![forbid(unsafe_code)]

use brera_codec::{encode_packet, project, quick};
use brera_core::{
    CompileSourceDescriptor, Diagnostic, Program, ProgramBundle, ProjectConfig, ProjectConfigValue,
    verify_program,
};
use brera_vm::{AsyncTask, AsyncTaskEvent, PrimitiveInput, Vm, VmEvent};
use serde_bytes::ByteBuf;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(message: &str);

    #[wasm_bindgen(js_namespace = globalThis, js_name = __breraCompileProgress)]
    fn report_compile_progress(
        phase: &str,
        completed: u32,
        total: u32,
        retained_source_bytes: u64,
        instruction_count: u32,
    );

}

fn root_vm(program: Program) -> Vm {
    Vm::new(program)
}

fn project_load_label(config: &ProjectConfig) -> Option<String> {
    let hidden = matches!(
        config.runtime_values.get("DisplayReport"),
        Some(ProjectConfigValue::Int(value)) if *value != 0
    );
    (!hidden && !config.load_label.is_empty()).then(|| config.load_label.clone())
}

mod codec;
mod compile;
mod dispatch;
mod protocol_generated;
mod wire;

use codec::{decode as decode_codec, encode as encode_codec};
#[cfg(test)]
use compile::load_program;
use compile::{
    CompileFailure, LoadProgramError, StreamedCompileSession, decode_compile_artifact,
    encode_compile_artifact, finish_streamed_session, load_program_deferred,
    prepare_streamed_session,
};
use protocol_generated::{
    ApproximationEvent, ExecutionSummary, PROTOCOL_VERSION, ProjectDataFile, Request,
    RequestPacket, Response,
};
use wire::{
    compile_stats as wire_compile_stats, console_display as wire_console_display,
    diagnostic as wire_diagnostic, is_terminal_task_event, reload_issues as wire_reload_issues,
    skipped_functions as wire_skipped_functions, task_event as wire_task_event,
};

pub const WORKER_PROTOCOL_VERSION: u32 = PROTOCOL_VERSION;

#[wasm_bindgen]
pub struct Runtime {
    vm: Option<Vm>,
    task: Option<AsyncTask>,
    task_terminal: Option<AsyncTaskEvent>,
    restore_transaction: Option<RestoreTransaction>,
    next_restore_transaction_id: u64,
    streamed_compile: Option<dispatch::StreamedCompileState>,
    artifact_timing_enabled: bool,
    artifact_timing: Vec<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransactionKind {
    Restore,
    Reload,
}

struct RestoreTransaction {
    kind: TransactionKind,
    id: u64,
    candidate: Option<Vm>,
    old_vm: Option<Vm>,
    old_task: Option<AsyncTask>,
    old_task_terminal: Option<AsyncTaskEvent>,
}

#[wasm_bindgen]
impl Runtime {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        install_panic_hook();
        Self {
            vm: None,
            task: None,
            task_terminal: None,
            restore_transaction: None,
            next_restore_transaction_id: 1,
            streamed_compile: None,
            artifact_timing_enabled: false,
            artifact_timing: Vec::new(),
        }
    }

    pub fn ready(&self) -> Vec<u8> {
        encode(&Response::Ready {
            protocol: PROTOCOL_VERSION,
        })
    }

    pub fn dispatch(&mut self, bytes: &[u8]) -> Vec<u8> {
        dispatch::dispatch(self, bytes, false)
    }

    pub fn dispatch_files(&mut self, bytes: &[u8]) -> Vec<u8> {
        dispatch::dispatch(self, bytes, true)
    }

    pub fn prepare_compatibility_step(&self) -> bool {
        self.vm.as_ref().is_none_or(Vm::prepare_compatibility_step)
    }

    pub fn set_artifact_timing(&mut self, enabled: bool) {
        self.artifact_timing_enabled = enabled;
        self.artifact_timing.clear();
    }

    pub fn take_artifact_timing(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.artifact_timing)
    }

    pub fn compile_source(&mut self, index: usize, text: &str) -> Vec<u8> {
        encode(&dispatch::continue_streamed_compile(self, index, text))
    }
    fn clear_task(&mut self) {
        self.task = None;
        self.task_terminal = None;
    }

    fn wire_task_event(&mut self, event: Option<AsyncTaskEvent>) -> Response {
        let Some(event) = event.or_else(|| self.task_terminal.clone()) else {
            return Response::Error {
                message: "async task is not started".into(),
            };
        };
        if is_terminal_task_event(&event) {
            self.task = None;
            self.task_terminal = Some(event.clone());
        }
        wire_task_event(event)
    }
}

fn install_panic_hook() {
    #[cfg(target_arch = "wasm32")]
    {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(|| {
            std::panic::set_hook(Box::new(|info| console_error(&info.to_string())));
        });
    }
}

#[cfg(test)]
fn prepare_project(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
) -> Result<ProgramBundle, String> {
    prepare_project_with_warnings(bundle, data_files).map(|(bundle, _)| bundle)
}

fn prepare_project_config(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
) -> Result<ProgramBundle, String> {
    project::prepare_config(
        bundle,
        data_files
            .into_iter()
            .map(|file| project::ProjectFile {
                path: file.path,
                text: file.text,
                layer: file.layer.unwrap_or_default(),
            })
            .collect(),
    )
}

fn prepare_project_with_warnings(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
) -> Result<(ProgramBundle, Vec<Diagnostic>), String> {
    let (bundle, warnings) = project::prepare_with_warnings(
        bundle,
        data_files
            .into_iter()
            .map(|file| project::ProjectFile {
                path: file.path,
                text: file.text,
                layer: file.layer.unwrap_or_default(),
            })
            .collect(),
    )?;
    let diagnostics = warnings
        .into_iter()
        .map(|warning| {
            Diagnostic::warning(
                "W_PROJECT_CSV",
                format!("{}: {}", warning.path, warning.message),
                brera_core::Span::line(0, warning.line as u32, 0),
            )
        })
        .collect();
    Ok((bundle, diagnostics))
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

fn encode(response: &Response) -> Vec<u8> {
    encode_packet(response).unwrap_or_else(|error| encode_protocol_error(error.to_string()))
}

fn encode_protocol_error(error: String) -> Vec<u8> {
    encode_packet(&Response::Error {
        message: format!("protocol encode failure: {error}"),
    })
    .expect("protocol error response must encode")
}

#[cfg(test)]
mod tests {
    use brera_codec::{decode_packet, esav, quick};
    use brera_core::{
        CompatibilityProfile, CompileSourceDescriptor, EastAsianLanguage, EraString, ProgramBundle,
        ProgramSource,
    };
    use serde::{Deserialize, Serialize};

    use super::protocol_generated::{CodecDocument, CodecFormat};
    use super::{
        PROTOCOL_VERSION, ProjectDataFile, Runtime, decode_codec, decode_compile_artifact,
        encode_codec, encode_packet, encode_protocol_error, load_program, prepare_project,
        prepare_project_config,
    };

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TestRequestPacket {
        protocol: u32,
        request: TestRequest,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TestProjectDataFile {
        path: String,
        text: String,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TestCompileArtifact<'a> {
        version: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        compiler_version: Option<u32>,
        cache_identity: &'a str,
        program: &'a brera_core::Program,
    }

    #[derive(Serialize)]
    #[serde(
        tag = "type",
        rename_all = "camelCase",
        rename_all_fields = "camelCase"
    )]
    enum TestRequest {
        PrepareProject {
            bundle: Box<ProgramBundle>,
            data_files: Vec<TestProjectDataFile>,
        },
        Load {
            bundle: Box<ProgramBundle>,
            data_files: Vec<TestProjectDataFile>,
            cached_program: Option<Vec<u8>>,
        },
        LoadStreamed {
            bundle: Box<ProgramBundle>,
            sources: Vec<CompileSourceDescriptor>,
            data_files: Vec<TestProjectDataFile>,
            cache_identity: Option<String>,
        },
        ReloadStreamed {
            bundle: Box<ProgramBundle>,
            sources: Vec<CompileSourceDescriptor>,
            data_files: Vec<TestProjectDataFile>,
            cache_identity: Option<String>,
        },
        CompileSource {
            index: u32,
            text: String,
        },
        LoadArtifact {
            cache_identity: String,
            artifact: Vec<u8>,
        },
        Reload {
            bundle: Box<ProgramBundle>,
            data_files: Vec<TestProjectDataFile>,
            cached_program: Option<Vec<u8>>,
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
        ReloadAbort {
            transaction_id: u64,
        },
        Run {
            budget: u32,
        },
        ClearMacroMessageSkip,
        Artifact {
            cache_identity: String,
        },
        Hotkey {
            key_data: i32,
        },
        Evaluate {
            expression: String,
        },
        DebugConfigure {
            breakpoints: Vec<brera_vm::DebugBreakpoint>,
        },
        DebugCommand {
            command: brera_vm::DebugCommand,
        },
        TaskStart {
            function: String,
            arguments: Vec<brera_vm::Value>,
        },
        TaskStartOwned {
            function: String,
            arguments: Vec<brera_vm::Value>,
        },
        TaskRun {
            budget: u32,
        },
        TaskHostResponse {
            id: u64,
            response: brera_vm::HostResponse,
        },
        TaskCancel,
        Restore {
            data: Vec<u8>,
            #[serde(skip_serializing_if = "Option::is_none")]
            debug_pause: Option<brera_vm::VmEvent>,
        },
        RestorePrepare {
            data: Vec<u8>,
        },
        RestoreCommit {
            transaction_id: u64,
        },
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TestDiagnostic {
        severity: String,
        code: String,
        message: String,
        span: brera_core::Span,
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TestReloadIssue {
        kind: String,
        index: Option<u32>,
        current: Option<String>,
        candidate: Option<String>,
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    struct TestConsoleDisplay {
        window_x: i32,
        window_y: i32,
        font_size: i32,
        line_height: i32,
        sizable_window: bool,
        font_name: String,
        draw_line_string: String,
        foreground_color: u32,
        background_color: u32,
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    #[serde(
        tag = "type",
        rename_all = "camelCase",
        rename_all_fields = "camelCase"
    )]
    enum TestResponse {
        Empty,
        ProjectPrepared {
            load_label: Option<String>,
            console_display: TestConsoleDisplay,
        },
        Loaded {
            artifact: Option<serde_bytes::ByteBuf>,
            cache_hit: bool,
            console_display: TestConsoleDisplay,
        },
        CompileSource {
            index: u32,
        },
        CompileFailed {
            diagnostics: Vec<TestDiagnostic>,
        },
        ReloadPrepared {
            transaction_id: u64,
            console_display: TestConsoleDisplay,
            artifact: Option<serde_bytes::ByteBuf>,
        },
        ReloadCommitted,
        ReloadFinalized,
        ReloadAborted,
        ReloadRejected {
            reason: String,
            issues: Vec<TestReloadIssue>,
            artifact: Option<serde_bytes::ByteBuf>,
        },
        Event {
            event: brera_vm::VmEvent,
        },
        Hotkey {
            available: bool,
            value: Option<i64>,
        },
        Evaluation {
            value: brera_vm::Value,
        },
        EvaluationFailed {
            fault: brera_vm::RuntimeFault,
        },
        DebugConfigured {
            breakpoints: Vec<brera_vm::DebugBreakpointResolution>,
        },
        DebugCommandAccepted,
        TaskStarted,
        TaskEvent {
            state: String,
            value: Option<brera_vm::Value>,
            fault: Option<brera_vm::RuntimeFault>,
        },
        TaskHostRequest {
            id: u64,
            request: brera_vm::HostRequest,
        },
        Restored {
            event: Option<brera_vm::VmEvent>,
        },
        Bytes {
            data: serde_bytes::ByteBuf,
        },
        Error {
            message: String,
        },
    }

    fn bundle() -> ProgramBundle {
        ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "main.erb".into(),
                text: "@MAIN\nDAY:0 = 0\nRETURN 7\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        }
    }

    #[test]
    fn defers_fresh_artifacts_until_requested() {
        let mut runtime = Runtime::new();
        let loaded = dispatch(
            &mut runtime,
            TestRequest::Load {
                bundle: Box::new(bundle()),
                data_files: vec![],
                cached_program: None,
            },
        );
        let TestResponse::Loaded {
            artifact,
            cache_hit,
            ..
        } = loaded
        else {
            panic!("expected loaded response, got {loaded:?}");
        };
        assert!(!cache_hit);
        assert!(artifact.is_none());

        let TestResponse::Bytes { data } = dispatch(
            &mut runtime,
            TestRequest::Artifact {
                cache_identity: "test-source".into(),
            },
        ) else {
            panic!("expected artifact bytes");
        };
        let program = decode_compile_artifact(data.as_ref(), Some("test-source")).unwrap();
        assert!(brera_core::verify_program(&program).is_empty());

        runtime.set_artifact_timing(true);
        let TestResponse::Error { message } = dispatch(
            &mut runtime,
            TestRequest::LoadArtifact {
                cache_identity: "other-source".into(),
                artifact: data.to_vec(),
            },
        ) else {
            panic!("expected source identity rejection");
        };
        assert!(message.contains("source identity mismatch"));
        assert_eq!(runtime.take_artifact_timing().len(), 4);

        let TestResponse::Loaded { cache_hit, .. } = dispatch(
            &mut runtime,
            TestRequest::LoadArtifact {
                cache_identity: "test-source".into(),
                artifact: data.to_vec(),
            },
        ) else {
            panic!("expected cached artifact load");
        };
        assert!(cache_hit);
        assert_eq!(runtime.take_artifact_timing().len(), 4);
        runtime.set_artifact_timing(false);
        assert!(runtime.take_artifact_timing().is_empty());
    }

    #[test]
    fn direct_source_supply_matches_wire_progression() {
        let source = "@MAIN\nDAY:0 = 0\nRETURN 7\n";
        let mut streamed_bundle = bundle();
        streamed_bundle.sources.clear();
        let request = TestRequest::LoadStreamed {
            bundle: Box::new(streamed_bundle),
            sources: vec![CompileSourceDescriptor {
                path: "main.erb".into(),
                layer: 0,
                bytes: source.len() as u64,
            }],
            data_files: Vec::new(),
            cache_identity: None,
        };

        let mut wire_runtime = Runtime::new();
        let wire_first = dispatch_bytes(&mut wire_runtime, request);
        assert!(matches!(
            decode_packet::<TestResponse>(&wire_first).unwrap(),
            TestResponse::CompileSource { index: 0 }
        ));
        let wire_final = dispatch_bytes(
            &mut wire_runtime,
            TestRequest::CompileSource {
                index: 0,
                text: source.into(),
            },
        );

        let mut direct_runtime = Runtime::new();
        let direct_first = dispatch_bytes(
            &mut direct_runtime,
            TestRequest::LoadStreamed {
                bundle: Box::new({
                    let mut bundle = bundle();
                    bundle.sources.clear();
                    bundle
                }),
                sources: vec![CompileSourceDescriptor {
                    path: "main.erb".into(),
                    layer: 0,
                    bytes: source.len() as u64,
                }],
                data_files: Vec::new(),
                cache_identity: None,
            },
        );
        assert_eq!(wire_first, direct_first);
        let direct_final = direct_runtime.compile_source(0, source);
        assert_eq!(wire_final, direct_final);
        assert!(matches!(
            decode_packet::<TestResponse>(&direct_final).unwrap(),
            TestResponse::CompileSource { index: 0 }
        ));
        let wire_loaded = dispatch_bytes(
            &mut wire_runtime,
            TestRequest::CompileSource {
                index: 0,
                text: source.into(),
            },
        );
        let direct_loaded = direct_runtime.compile_source(0, source);
        assert_eq!(wire_loaded, direct_loaded);
        assert!(matches!(
            decode_packet::<TestResponse>(&direct_loaded).unwrap(),
            TestResponse::Loaded { .. }
        ));
    }

    #[test]
    fn direct_source_supply_rejects_missing_index() {
        let mut runtime = Runtime::new();
        assert!(matches!(
            decode_packet::<TestResponse>(&runtime.compile_source(0, "")).unwrap(),
            TestResponse::Error { message } if message == "streamed compile is not pending"
        ));
        let mut streamed_bundle = bundle();
        streamed_bundle.sources.clear();
        let first = dispatch(
            &mut runtime,
            TestRequest::LoadStreamed {
                bundle: Box::new(streamed_bundle),
                sources: vec![CompileSourceDescriptor {
                    path: "main.erb".into(),
                    layer: 0,
                    bytes: 15,
                }],
                data_files: Vec::new(),
                cache_identity: None,
            },
        );
        assert!(matches!(first, TestResponse::CompileSource { index: 0 }));
        let response =
            decode_packet::<TestResponse>(&runtime.compile_source(1, "@MAIN\nRETURN 7\n")).unwrap();
        assert!(matches!(
            response,
            TestResponse::CompileFailed { diagnostics }
                if diagnostics.iter().any(|diagnostic| diagnostic.code == "E_SOURCE_STATE")
        ));
        assert!(matches!(
            decode_packet::<TestResponse>(&runtime.compile_source(0, "")).unwrap(),
            TestResponse::Error { message } if message == "streamed compile is not pending"
        ));
    }

    #[test]
    fn sends_resolved_console_display_config() {
        let mut runtime = Runtime::new();
        let TestResponse::Loaded {
            console_display, ..
        } = dispatch(
            &mut runtime,
            TestRequest::Load {
                bundle: Box::new(bundle()),
                data_files: vec![
                    TestProjectDataFile {
                        path: "emuera.config".into(),
                        text: "Window width:640\nWindow height:360\nFont size:16\nLine height:20\nChangeable window height:NO\nFont name:Brera Mono\n".into(),
                    },
                    TestProjectDataFile {
                        path: "_Replace.csv".into(),
                        text: "DRAWLINE文字,=-\n".into(),
                    },
                ],
                cached_program: None,
            },
        )
        else {
            panic!("expected loaded response");
        };
        assert_eq!(
            console_display,
            TestConsoleDisplay {
                window_x: 640,
                window_y: 360,
                font_size: 16,
                line_height: 20,
                sizable_window: false,
                font_name: "Brera Mono".into(),
                draw_line_string: "=-".into(),
                foreground_color: 0xc0_c0_c0,
                background_color: 0,
            }
        );
    }

    #[test]
    fn root_vm_emits_the_resolved_load_label() {
        let (program, _, _) = load_program(
            bundle(),
            vec![
                ProjectDataFile {
                    path: "emuera.config".into(),
                    text: "Window width:640\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "_Replace.csv".into(),
                    text: "起動時簡略表示,Fixture Loading...\n".into(),
                    layer: None,
                },
            ],
            None,
        )
        .unwrap();
        let mut vm = brera_vm::Vm::new(program);
        let brera_vm::VmEvent::OutputBatch { ops } = vm.run(100) else {
            panic!("expected startup output");
        };
        assert!(matches!(
            ops.first(),
            Some(brera_vm::OutputOp::SingleLine { text }) if text.to_string_lossy() == "Fixture Loading..."
        ));
    }

    #[test]
    fn prepares_the_load_label_and_console_before_compilation() {
        let mut runtime = Runtime::new();
        let response = dispatch(
            &mut runtime,
            TestRequest::PrepareProject {
                bundle: Box::new(bundle()),
                data_files: vec![
                    TestProjectDataFile {
                        path: "emuera.config".into(),
                        text: "Window width:640\nWindow height:360\n".into(),
                    },
                    TestProjectDataFile {
                        path: "_Replace.csv".into(),
                        text: "起動時簡略表示,Fixture Loading...\n".into(),
                    },
                ],
            },
        );
        assert!(matches!(
            response,
            TestResponse::ProjectPrepared {
                load_label,
                console_display: TestConsoleDisplay { window_x: 640, window_y: 360, .. },
            }
                if load_label.as_deref() == Some("Fixture Loading...")
        ));
    }

    #[test]
    fn rejects_ambiguous_runtime_config_aliases_in_project_preview() {
        let mut runtime = Runtime::new();
        let response = dispatch(
            &mut runtime,
            TestRequest::PrepareProject {
                bundle: Box::new(bundle()),
                data_files: vec![
                    TestProjectDataFile {
                        path: "CSV/DEFAULT.CONFIG".into(),
                        text: "Search subfolders:YES\n".into(),
                    },
                    TestProjectDataFile {
                        path: "csv/Default.Config".into(),
                        text: "Search subfolders:NO\n".into(),
                    },
                ],
            },
        );
        assert!(matches!(
            response,
            TestResponse::Error { message }
                if message.contains("ambiguous runtime config aliases")
        ));
    }

    #[test]
    fn prepares_load_label_without_materializing_project_tables() {
        let prepared = prepare_project_config(
            bundle(),
            vec![
                ProjectDataFile {
                    path: "_Replace.csv".into(),
                    text: "起動時簡略表示,Fixture Loading...\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/Chara1.csv".into(),
                    text: "NO,1\nABL,Skill,9\n".into(),
                    layer: None,
                },
            ],
        );
        let prepared = prepared.unwrap();
        assert_eq!(
            prepared
                .project_config
                .as_ref()
                .map(|config| config.load_label.as_str()),
            Some("Fixture Loading...")
        );
        assert!(prepared.initial_variables.is_empty());
        assert!(prepared.character_templates.is_empty());
    }

    fn dispatch_bytes(runtime: &mut Runtime, request: TestRequest) -> Vec<u8> {
        let request = encode_packet(&TestRequestPacket {
            protocol: PROTOCOL_VERSION,
            request,
        })
        .unwrap();
        runtime.dispatch(&request)
    }

    fn dispatch(runtime: &mut Runtime, request: TestRequest) -> TestResponse {
        decode_packet(&dispatch_bytes(runtime, request)).unwrap()
    }

    #[test]
    fn protocol_encode_fallback_is_a_valid_error_packet() {
        let response: TestResponse =
            decode_packet(&encode_protocol_error("fixture".into())).unwrap();
        assert!(matches!(
            response,
            TestResponse::Error { message }
                if message == "protocol encode failure: fixture"
        ));
    }

    fn consume_load_label(runtime: &mut Runtime) {
        assert!(matches!(
            dispatch(runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::OutputBatch { ops }
            } if matches!(ops.first(),
                Some(brera_vm::OutputOp::SingleLine { text })
                    if text.to_string_lossy() == "Now Loading..."
            ) && ops.len() == 1
        ));
    }

    #[test]
    fn clears_macro_message_skip_without_consuming_input() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "main.erb".into(),
                text: "@SYSTEM_TITLE\nINPUT\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::NeedInput { .. }
            }
        ));
        let vm = runtime.vm.as_mut().expect("loaded VM");
        vm.set_message_skip(true);
        vm.set_macro_message_skip(true);
        let before = vm.snapshot();

        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ClearMacroMessageSkip),
            TestResponse::Empty
        ));
        let after = runtime.vm.as_ref().expect("loaded VM").snapshot();
        assert_eq!(after.waiting, before.waiting);
        assert!(after.message_skip);
        assert!(!after.macro_message_skip);
    }

    #[test]
    fn macro_message_skip_clear_waits_for_restore_transaction() {
        let mut runtime = Runtime::new();
        runtime.restore_transaction = Some(super::RestoreTransaction {
            kind: super::TransactionKind::Restore,
            id: 1,
            candidate: None,
            old_vm: None,
            old_task: None,
            old_task_terminal: None,
        });
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ClearMacroMessageSkip),
            TestResponse::Error { message } if message == "runtime state is in transition"
        ));
    }

    #[test]
    fn failed_load_aborts_pending_restore_transactions() {
        for committed in [false, true] {
            for artifact in [false, true] {
                let mut runtime = Runtime::new();
                dispatch(
                    &mut runtime,
                    TestRequest::Load {
                        bundle: Box::new(bundle()),
                        data_files: Vec::new(),
                        cached_program: None,
                    },
                );
                let before = runtime.vm.as_ref().unwrap().snapshot();
                dispatch_bytes(
                    &mut runtime,
                    TestRequest::RestorePrepare {
                        data: quick::encode(&before).unwrap(),
                    },
                );
                let transaction_id = runtime.restore_transaction.as_ref().unwrap().id;
                if committed {
                    dispatch_bytes(&mut runtime, TestRequest::RestoreCommit { transaction_id });
                    assert!(
                        runtime
                            .restore_transaction
                            .as_ref()
                            .unwrap()
                            .old_vm
                            .is_some()
                    );
                }
                assert!(matches!(
                    dispatch(
                        &mut runtime,
                        TestRequest::Reload {
                            bundle: Box::new(bundle()),
                            data_files: Vec::new(),
                            cached_program: None,
                        },
                    ),
                    TestResponse::Error { message } if message == "runtime state is in transition"
                ));
                assert_eq!(
                    runtime.restore_transaction.as_ref().unwrap().id,
                    transaction_id
                );
                let response = if artifact {
                    dispatch(
                        &mut runtime,
                        TestRequest::LoadArtifact {
                            cache_identity: "invalid".into(),
                            artifact: Vec::new(),
                        },
                    )
                } else {
                    let mut invalid = bundle();
                    invalid.sources[0].text = "#DIM BROKEN, -1\n@MAIN\nRETURN\n".into();
                    dispatch(
                        &mut runtime,
                        TestRequest::Load {
                            bundle: Box::new(invalid),
                            data_files: Vec::new(),
                            cached_program: None,
                        },
                    )
                };
                assert!(matches!(
                    response,
                    TestResponse::Error { .. } | TestResponse::CompileFailed { .. }
                ));
                assert!(runtime.restore_transaction.is_none());
                assert_eq!(
                    runtime.vm.as_ref().unwrap().snapshot().variables,
                    before.variables
                );
            }
        }
    }

    #[test]
    fn routes_hotkeys_through_the_worker_protocol() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![
                ProgramSource {
                    path: "main.erb".into(),
                    text: "@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(2)\nRESULT = HOTKEY_STATE(0, 1)\nRESULT = HOTKEY_STATE(1, 405)\nINPUT\nRETURN\n"
                        .into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "HOTKEY.ERB".into(),
                    text: "@HOTKEY(KEY)\nIF STATE:0 == 1\nSIF KEY == KEYS:G\nRETURN STATE:1\nENDIF\nRETURN -1\n"
                        .into(),
                    layer: 0,
                },
            ],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::NeedInput { .. }
            }
        ));
        let mapped = dispatch(
            &mut runtime,
            TestRequest::Hotkey {
                key_data: i32::from(b'G'),
            },
        );
        assert!(
            matches!(
                mapped,
                TestResponse::Hotkey {
                    available: true,
                    value: Some(405)
                }
            ),
            "{mapped:?}"
        );
        let unmapped = dispatch(
            &mut runtime,
            TestRequest::Hotkey {
                key_data: i32::from(b'A'),
            },
        );
        assert!(
            matches!(
                unmapped,
                TestResponse::Hotkey {
                    available: true,
                    value: Some(-1)
                }
            ),
            "{unmapped:?}"
        );
    }

    #[test]
    fn routes_debugger_through_the_worker_protocol() {
        let mut runtime = Runtime::new();
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "debug.erb".into(),
                text: "@SYSTEM_TITLE\nVALUE = 1\nINPUT\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::DebugConfigure {
                    breakpoints: vec![brera_vm::DebugBreakpoint {
                        id: 1,
                        source: 0,
                        line: 2,
                        condition: None,
                        enabled: true,
                    }],
                }
            ),
            TestResponse::DebugConfigured { breakpoints }
                if breakpoints == vec![brera_vm::DebugBreakpointResolution { id: 1, resolved: true }]
        ));
        let TestResponse::Event {
            event:
                pause @ brera_vm::VmEvent::DebugPause {
                    reason: brera_vm::DebugPauseReason::Breakpoint,
                    ..
                },
        } = dispatch(&mut runtime, TestRequest::Run { budget: 100 })
        else {
            panic!("expected breakpoint pause");
        };
        let data = quick::encode_vm(runtime.vm.as_ref().unwrap()).unwrap();
        let mut wrong_pause = pause.clone();
        if let brera_vm::VmEvent::DebugPause { span, .. } = &mut wrong_pause {
            span.line += 1;
        }
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Restore {
                    data: data.clone(),
                    debug_pause: Some(wrong_pause)
                }
            ),
            TestResponse::Error { .. }
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Restore { data, debug_pause: Some(pause.clone()) }),
            TestResponse::Restored { event: Some(event) } if event == pause
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::DebugCommand {
                    command: brera_vm::DebugCommand::StepInto,
                }
            ),
            TestResponse::DebugCommandAccepted
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::DebugPause {
                    reason: brera_vm::DebugPauseReason::Step,
                    ..
                }
            }
        ));
    }

    #[test]
    fn evaluates_expressions_through_the_worker_protocol() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "main.erb".into(),
                text: "@SYSTEM_TITLE\nX = 9\nINPUT\nRETURN\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::NeedInput { .. }
            }
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Evaluate {
                    expression: "X * 3".into()
                }
            ),
            TestResponse::Evaluation {
                value: brera_vm::Value::Int(27)
            }
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Evaluate {
                    expression: "UNKNOWN".into()
                }
            ),
            TestResponse::EvaluationFailed { fault }
                if fault.code == "E_REPL_VARIABLE"
        ));
    }

    #[test]
    fn runs_isolated_tasks_through_the_worker_protocol() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "task.erb".into(),
                text: "@TASK(ARG:0)\n#FUNCTION\nRETURNF ARG:0 + 2\n@OUTPUT()\n#FUNCTION\nPRINTL forbidden\nRETURNF 0\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::TaskStart {
                    function: "TASK".into(),
                    arguments: vec![brera_vm::Value::Int(40)],
                }
            ),
            TestResponse::TaskStarted
        ));
        let (other_program, _, _) = load_program(self::bundle(), Vec::new(), None).unwrap();
        let incompatible = quick::encode(&brera_vm::Vm::new(other_program).snapshot()).unwrap();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Restore {
                    data: incompatible,
                    debug_pause: None
                }
            ),
            TestResponse::Error { .. }
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 }),
            TestResponse::TaskEvent {
                state,
                value: Some(brera_vm::Value::Int(42)),
                fault: None,
            } if state == "complete"
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::TaskCancel),
            TestResponse::TaskEvent {
                state,
                value: Some(brera_vm::Value::Int(42)),
                fault: None,
            } if state == "complete"
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 }),
            TestResponse::TaskEvent {
                state,
                value: Some(brera_vm::Value::Int(42)),
                fault: None,
            } if state == "complete"
        ));

        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::TaskStart {
                    function: "OUTPUT".into(),
                    arguments: Vec::new(),
                }
            ),
            TestResponse::TaskStarted
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 }),
            TestResponse::TaskEvent {
                state,
                value: None,
                fault: Some(fault),
            } if state == "fault" && fault.code == "E_ASYNC_OUTPUT"
        ));
    }

    #[test]
    fn owned_task_reuses_the_worker_with_a_new_snapshot() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "task.erb".into(),
                text: "@SYSTEM_TITLE\nMONEY = 40\nINPUT\nRETURN\n@TASK(ARG:0)\n#FUNCTION\nRETURNF MONEY + ARG:0\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        loop {
            match runtime.vm.as_mut().unwrap().run(100) {
                brera_vm::VmEvent::NeedInput { .. } => break,
                brera_vm::VmEvent::Yield | brera_vm::VmEvent::OutputBatch { .. } => {}
                event => panic!("unexpected event: {event:?}"),
            }
        }
        let snapshot = quick::encode(&runtime.vm.as_ref().unwrap().snapshot()).unwrap();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::TaskStartOwned {
                    function: "MISSING".into(),
                    arguments: Vec::new(),
                }
            ),
            TestResponse::TaskEvent { state, fault: Some(fault), .. }
                if state == "fault" && fault.code == "E_ASYNC_FUNCTION"
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Restore {
                    data: snapshot.clone(),
                    debug_pause: None,
                }
            ),
            TestResponse::Restored { .. }
        ));
        for argument in [2, 3] {
            assert!(matches!(
                dispatch(
                    &mut runtime,
                    TestRequest::TaskStartOwned {
                        function: "TASK".into(),
                        arguments: vec![brera_vm::Value::Int(argument)],
                    }
                ),
                TestResponse::TaskStarted
            ));
            assert!(matches!(
                dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 }),
                TestResponse::TaskEvent { state, value: Some(brera_vm::Value::Int(value)), fault: None }
                    if state == "complete" && value == 40 + argument
            ));
            assert!(matches!(
                dispatch(
                    &mut runtime,
                    TestRequest::Restore {
                        data: snapshot.clone(),
                        debug_pause: None,
                    }
                ),
                TestResponse::Restored { .. }
            ));
        }
    }

    #[test]
    fn async_host_faults_are_terminal_through_the_worker_protocol() {
        let bundle = ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "task.erb".into(),
                text: "@TASK()\n#FUNCTION\nRETURNF ASYNCMEMGET(7, 0)\n".into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(bundle),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::TaskStart {
                    function: "TASK".into(),
                    arguments: Vec::new(),
                }
            ),
            TestResponse::TaskStarted
        ));
        let TestResponse::TaskHostRequest { id, .. } =
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 })
        else {
            panic!("expected shared memory host request");
        };
        let TestResponse::TaskEvent { state, fault, .. } = dispatch(
            &mut runtime,
            TestRequest::TaskHostResponse {
                id: id + 1,
                response: brera_vm::HostResponse::Error {
                    message: "invalid shared memory handle".into(),
                },
            },
        ) else {
            panic!("expected terminal task fault");
        };
        assert_eq!(state, "fault");
        assert_eq!(
            fault.as_ref().map(|fault| fault.code.as_str()),
            Some("E_HOST_GENERATION")
        );
        let TestResponse::TaskHostRequest { id: active_id, .. } =
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 })
        else {
            panic!("stale host response must leave the task waiting");
        };
        assert_eq!(active_id, id);
        let TestResponse::TaskEvent { state, fault, .. } = dispatch(
            &mut runtime,
            TestRequest::TaskHostResponse {
                id,
                response: brera_vm::HostResponse::Error {
                    message: "invalid shared memory handle".into(),
                },
            },
        ) else {
            panic!("expected terminal task fault");
        };
        assert_eq!(state, "fault");
        assert_eq!(
            fault.as_ref().map(|fault| fault.code.as_str()),
            Some("E_ASYNCMEM_HOST")
        );
        let TestResponse::TaskEvent { state, fault, .. } =
            dispatch(&mut runtime, TestRequest::TaskRun { budget: 100 })
        else {
            panic!("expected cached terminal task fault");
        };
        assert_eq!(state, "fault");
        assert_eq!(
            fault.as_ref().map(|fault| fault.code.as_str()),
            Some("E_ASYNCMEM_HOST")
        );
    }

    #[test]
    fn returns_structured_compile_diagnostics() {
        let mut source = bundle();
        source.sources[0].path = "BROKEN.ERH".into();
        source.sources[0].text = "#DIM VALUE, nope\n".into();
        let mut runtime = Runtime::new();
        let response = dispatch(
            &mut runtime,
            TestRequest::Load {
                bundle: Box::new(source),
                data_files: Vec::new(),
                cached_program: None,
            },
        );
        let TestResponse::CompileFailed { diagnostics } = response else {
            panic!("expected compile diagnostics, got {response:?}");
        };
        assert!(!diagnostics.is_empty());
        assert_eq!(diagnostics[0].severity, "error");
        assert_eq!(diagnostics[0].span.source, 0);
        assert!(diagnostics[0].span.line > 0);
    }

    #[test]
    fn reloads_compatible_programs_and_reports_layout_rejections() {
        let source = |dimension: u32, message: &str| ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "main.erb".into(),
                text: format!(
                    "#DIM STATE, {dimension}\n@SYSTEM_TITLE\nINPUT\nPRINTL {message}\nRETURN\n"
                ),
                layer: 0,
            }],
            ..ProgramBundle::default()
        };
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(source(2, "old")),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100 }),
            TestResponse::Event {
                event: brera_vm::VmEvent::NeedInput { .. }
            }
        ));
        let old_id = runtime.vm.as_ref().unwrap().program().program_id;
        let prepare = |runtime: &mut Runtime| {
            dispatch(
                runtime,
                TestRequest::Reload {
                    bundle: Box::new(source(2, "new")),
                    data_files: Vec::new(),
                    cached_program: None,
                },
            )
        };
        let TestResponse::ReloadPrepared { transaction_id, .. } = prepare(&mut runtime) else {
            panic!("expected reload preparation");
        };
        assert_eq!(runtime.vm.as_ref().unwrap().program().program_id, old_id);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::RestoreCommit { transaction_id }),
            TestResponse::Error { .. }
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ReloadCommit { transaction_id }),
            TestResponse::ReloadCommitted
        ));
        assert_ne!(runtime.vm.as_ref().unwrap().program().program_id, old_id);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ReloadAbort { transaction_id }),
            TestResponse::ReloadAborted
        ));
        assert_eq!(runtime.vm.as_ref().unwrap().program().program_id, old_id);
        let TestResponse::ReloadPrepared { transaction_id, .. } = prepare(&mut runtime) else {
            panic!("expected reload preparation");
        };
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ReloadCommit { transaction_id }),
            TestResponse::ReloadCommitted
        ));
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::ReloadFinalize { transaction_id }),
            TestResponse::ReloadFinalized
        ));
        assert_ne!(runtime.vm.as_ref().unwrap().program().program_id, old_id);
        let rejected = dispatch(
            &mut runtime,
            TestRequest::Reload {
                bundle: Box::new(source(3, "new")),
                data_files: Vec::new(),
                cached_program: None,
            },
        );
        let TestResponse::ReloadRejected { reason, issues, .. } = rejected else {
            panic!("expected reload rejection, got {rejected:?}");
        };
        assert!(reason.contains("layout is incompatible"));
        assert!(issues.iter().any(|issue| issue.kind == "variable"));
    }

    #[test]
    fn reuses_verified_compile_artifact() {
        let mut source = bundle();
        source.sources[0].text = "@MAIN\nX = MOUSESKIP()\nRETURN\n".into();
        let (program, artifact, cache_hit) =
            load_program(source.clone(), Vec::new(), None).unwrap();
        assert!(!cache_hit);
        assert_eq!(program.diagnostics.len(), 1);
        let artifact = artifact.expect("fresh compilation must return an artifact");

        let (cached, replacement, cache_hit) =
            load_program(source, Vec::new(), Some(&artifact)).unwrap();
        assert!(cache_hit);
        assert_eq!(cached.diagnostics, program.diagnostics);
        assert!(replacement.is_none());
    }

    #[test]
    fn cached_artifact_refreshes_project_diagnostics() {
        let data_files = |text: &str| {
            vec![ProjectDataFile {
                path: "CSV/ABL.als".into(),
                text: text.into(),
                layer: None,
            }]
        };
        let good = "1,Skill\n";
        let bad = "1,Skill\n\"unterminated\n";
        let moved = "1,Skill\n\n\"unterminated\n";
        let mut source = bundle();
        source.sources[0].text = "@MAIN\nX = MOUSESKIP()\nRETURN\n".into();
        for initial in [good, bad] {
            let (_, artifact, cache_hit) =
                load_program(source.clone(), data_files(initial), None).unwrap();
            assert!(!cache_hit);
            let artifact = artifact.expect("fresh compilation must return an artifact");
            for current in [good, bad, moved] {
                let (fresh, _, _) =
                    load_program(source.clone(), data_files(current), None).unwrap();
                let (cached, replacement, cache_hit) =
                    load_program(source.clone(), data_files(current), Some(&artifact)).unwrap();
                assert!(cache_hit);
                assert!(replacement.is_none());
                assert_eq!(cached.diagnostics, fresh.diagnostics);
                assert_eq!(
                    cached
                        .diagnostics
                        .iter()
                        .filter(|diagnostic| diagnostic.code == "W_PROJECT_CSV")
                        .count(),
                    usize::from(current != good)
                );
                assert!(
                    cached
                        .diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.code != "W_PROJECT_CSV")
                );
            }
        }
    }

    #[test]
    fn compile_failure_preserves_project_warnings() {
        let mut source = bundle();
        source.sources.push(ProgramSource {
            path: "ERB/BROKEN.ERH".into(),
            text: "#DIM VALUE, nope\n".into(),
            layer: 0,
        });
        let data_files = vec![ProjectDataFile {
            path: "CSV/ABL.als".into(),
            text: "1,Skill\n\"unterminated\n".into(),
            layer: None,
        }];
        let result = load_program(source, data_files, None);
        let Err(super::compile::LoadProgramError::Compile(failure)) = result else {
            panic!("expected compile failure");
        };
        assert!(
            failure
                .diagnostics
                .iter()
                .any(|d| d.code == "W_PROJECT_CSV")
        );
        assert!(
            failure
                .diagnostics
                .iter()
                .any(|d| d.code != "W_PROJECT_CSV")
        );
    }

    #[test]
    fn cached_artifact_tracks_lazy_source_metadata() {
        let source = |companion: bool| {
            let mut sources = vec![
                ProgramSource {
                    path: "ERB/FEATURE.ERB".into(),
                    text: "@FEATURE\nRETURN\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "ERB/SYSTEM.ERB".into(),
                    text: "@SYSTEM_TITLE\nRETURN\n".into(),
                    layer: 0,
                },
            ];
            if companion {
                sources.insert(
                    0,
                    ProgramSource {
                        path: "ERB/FEATURE_t.ERB".into(),
                        text: "@FEATURE\nRETURN\n".into(),
                        layer: 0,
                    },
                );
            }
            ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                project_config: Some(brera_core::ProjectConfig {
                    use_lazy_loading: true,
                    ..Default::default()
                }),
                sources,
                ..Default::default()
            }
        };
        for initial in [false, true] {
            let (original, artifact, _) = load_program(source(initial), Vec::new(), None).unwrap();
            let artifact = artifact.unwrap();
            for current in [false, true] {
                let (cached, replacement, hit) =
                    load_program(source(current), Vec::new(), Some(&artifact)).unwrap();
                let (fresh, _, _) = load_program(source(current), Vec::new(), None).unwrap();
                assert_eq!(cached.program_id, original.program_id);
                assert_eq!(cached.source_order, fresh.source_order);
                assert_eq!(cached.diagnostics, fresh.diagnostics);
                assert_eq!(hit, initial == current);
                assert_eq!(replacement.is_some(), !hit);
            }
        }
    }

    #[test]
    fn ordinary_loads_cancel_pending_streams_on_failure() {
        let text = "@SYSTEM_TITLE\nRETURN\n";
        for reload in [false, true] {
            for artifact in [false, true] {
                let mut runtime = Runtime::new();
                assert!(matches!(
                    dispatch(
                        &mut runtime,
                        TestRequest::Load {
                            bundle: Box::new(bundle()),
                            data_files: Vec::new(),
                            cached_program: None,
                        }
                    ),
                    TestResponse::Loaded { .. }
                ));
                let old_id = runtime.vm.as_ref().unwrap().program().program_id;
                assert!(matches!(
                    dispatch(
                        &mut runtime,
                        TestRequest::LoadStreamed {
                            bundle: Box::new(ProgramBundle::default()),
                            sources: vec![CompileSourceDescriptor {
                                path: "stream.erb".into(),
                                layer: 0,
                                bytes: text.len() as u64,
                            }],
                            data_files: Vec::new(),
                            cache_identity: None,
                        }
                    ),
                    TestResponse::CompileSource { index: 0 }
                ));
                let broken = ProgramBundle {
                    sources: vec![ProgramSource {
                        path: "broken.erh".into(),
                        text: "#DIM VALUE, nope\n".into(),
                        layer: 0,
                    }],
                    ..Default::default()
                };
                let request = match (reload, artifact) {
                    (false, false) => TestRequest::Load {
                        bundle: Box::new(broken),
                        data_files: Vec::new(),
                        cached_program: None,
                    },
                    (true, false) => TestRequest::Reload {
                        bundle: Box::new(broken),
                        data_files: Vec::new(),
                        cached_program: None,
                    },
                    (false, true) => TestRequest::LoadArtifact {
                        cache_identity: "invalid".into(),
                        artifact: b"invalid".to_vec(),
                    },
                    (true, true) => TestRequest::ReloadArtifact {
                        cache_identity: "invalid".into(),
                        artifact: b"invalid".to_vec(),
                    },
                };
                assert!(matches!(
                    dispatch(&mut runtime, request),
                    TestResponse::CompileFailed { .. } | TestResponse::Error { .. }
                ));
                assert!(runtime.streamed_compile.is_none());
                assert!(matches!(dispatch(&mut runtime, TestRequest::CompileSource {
                    index: 0, text: text.into(),
                }), TestResponse::Error { message } if message == "streamed compile is not pending"));
                assert_eq!(runtime.vm.as_ref().unwrap().program().program_id, old_id);
            }
        }
    }

    #[test]
    fn streamed_reload_defers_artifact() {
        let mut runtime = Runtime::new();
        let mut initial = bundle();
        initial.sources[0].text = "@SYSTEM_TITLE\nINPUT\nRETURN\n".into();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::Load {
                    bundle: Box::new(initial.clone()),
                    data_files: Vec::new(),
                    cached_program: None,
                }
            ),
            TestResponse::Loaded { .. }
        ));
        consume_load_label(&mut runtime);
        assert!(matches!(
            dispatch(&mut runtime, TestRequest::Run { budget: 100_000 }),
            TestResponse::Event { .. }
        ));
        let mut source = initial;
        let text = source.sources[0].text.clone();
        let path = source.sources[0].path.clone();
        source.sources.clear();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::ReloadStreamed {
                    bundle: Box::new(source),
                    sources: vec![CompileSourceDescriptor {
                        path,
                        layer: 0,
                        bytes: text.len() as u64
                    }],
                    data_files: Vec::new(),
                    cache_identity: Some("reload".into()),
                }
            ),
            TestResponse::CompileSource { index: 0 }
        ));
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::CompileSource {
                    index: 0,
                    text: text.clone()
                }
            ),
            TestResponse::CompileSource { index: 0 }
        ));
        let result = dispatch(&mut runtime, TestRequest::CompileSource { index: 0, text });
        assert!(
            matches!(result, TestResponse::ReloadPrepared { artifact: None, .. }),
            "{result:?}"
        );
    }

    #[test]
    fn deferred_artifact_parts_match_whole_program() {
        let mut source = bundle();
        source.sources[0].text =
            format!("@SYSTEM_TITLE\n{}RETURN\n", "PRINTL hello\n".repeat(4100));
        let program = brera_core::compile_bundle(source).unwrap();
        let mut bytes = Vec::new();
        let mut part = 0;
        loop {
            let block = super::compile::encode_artifact_part(&program, "key", part).unwrap();
            if block.is_empty() {
                break;
            }
            if part > 0 {
                assert!(decode_compile_artifact(&bytes, Some("key")).is_err());
            }
            bytes.extend(block);
            part += 1;
        }
        assert!(part >= 3);
        assert_eq!(
            bytes,
            super::encode_compile_artifact(&program, "key").unwrap()
        );
        assert_eq!(
            decode_compile_artifact(&bytes, Some("key")).unwrap(),
            program
        );
        bytes.push(0);
        assert!(decode_compile_artifact(&bytes, Some("key")).is_err());
    }

    #[test]
    fn artifact_metadata_parts_cross_collection_boundaries() {
        let mut program = brera_core::compile_bundle(bundle()).unwrap();
        let mut layout = program.variable_layouts[0].clone();
        layout.character = true;
        layout.constant = false;
        layout.global = true;
        layout.reference = false;
        layout.save_data = true;
        layout.dynamic = false;
        layout.forbidden = true;
        let mut function = program.functions[0].clone();
        function.event = true;
        function.event_priority = false;
        function.event_later = true;
        function.event_single = false;
        function.callable = true;
        program
            .variable_layouts
            .extend(std::iter::repeat_n(layout, 4097));
        program
            .functions
            .extend(std::iter::repeat_n(function, 1025));
        program
            .strings
            .extend((0..129).map(|index| format!("value {index}")));

        let mut bytes = Vec::new();
        for part in 0..program.cache_metadata_parts() {
            let data = program.encode_cache_metadata_part(part).unwrap().unwrap();
            assert!(!data.is_empty(), "empty metadata part {part}");
            bytes.extend(data);
        }
        assert!(
            program
                .encode_cache_metadata_part(program.cache_metadata_parts())
                .unwrap()
                .is_none()
        );

        let mut metadata = program.clone();
        metadata.code = Default::default();
        assert_eq!(
            rmp_serde::from_slice::<brera_model::Program>(&bytes).unwrap(),
            metadata
        );

        let artifact = super::encode_compile_artifact(&program, "boundary").unwrap();
        assert_eq!(
            decode_compile_artifact(&artifact, Some("boundary")).unwrap(),
            program
        );
    }

    #[test]
    fn recompiles_corrupt_artifact() {
        let (_, artifact, cache_hit) =
            load_program(bundle(), Vec::new(), Some(b"not messagepack")).unwrap();
        assert!(!cache_hit);
        assert!(artifact.is_some());
    }

    #[test]
    fn rejects_artifact_with_non_callable_entry() {
        let mut source = bundle();
        source.sources[0].text = "@SYSTEM_TITLE\nPRINTL reachable\nRETURN\n".into();
        let (mut program, _, _) = load_program(source.clone(), Vec::new(), None).unwrap();
        let entry = program.entry.unwrap();
        let pc = program.functions[entry as usize].entry as usize;
        program.functions[entry as usize].callable = false;
        program.code[pc] = brera_core::Instruction::Call {
            function: u32::MAX,
            arguments: std::sync::Arc::from([]),
            tail: false,
            span: brera_core::Span::line(0, 1, 0),
        };
        let artifact = super::encode_compile_artifact(&program, "invalid-entry").unwrap();
        let mut runtime = Runtime::new();
        assert!(matches!(
            dispatch(
                &mut runtime,
                TestRequest::LoadArtifact {
                    cache_identity: "invalid-entry".into(),
                    artifact: artifact.clone(),
                },
            ),
            TestResponse::Error { message } if message == "cached program failed bytecode verification"
        ));
        assert!(runtime.vm.is_none());
        let (program, replacement, cache_hit) =
            load_program(source, Vec::new(), Some(&artifact)).unwrap();
        assert!(!cache_hit);
        assert!(replacement.is_some());
        assert!(brera_core::verify_program(&program).is_empty());
    }

    #[test]
    fn recompiles_unsupported_compile_artifact_version() {
        let program = brera_core::compile_bundle(bundle()).expect("compile fixture");
        let artifact = encode_packet(&TestCompileArtifact {
            version: 999,
            compiler_version: Some(brera_core::COMPILER_SEMANTIC_VERSION),
            cache_identity: "",
            program: &program,
        })
        .expect("encode artifact");

        let (_, replacement, cache_hit) =
            load_program(bundle(), Vec::new(), Some(&artifact)).unwrap();
        assert!(!cache_hit);
        assert!(replacement.is_some());
        let error = decode_compile_artifact(&artifact, None).expect_err("artifact rejected");
        assert!(
            error
                .to_string()
                .contains("unsupported compile artifact version 999")
        );
    }

    #[test]
    fn recompiles_mismatched_compiler_semantics() {
        let program = brera_core::compile_bundle(bundle()).unwrap();
        for compiler_version in [None, Some(brera_core::COMPILER_SEMANTIC_VERSION - 1)] {
            let artifact = encode_packet(&TestCompileArtifact {
                version: super::compile::COMPILE_ARTIFACT_VERSION,
                compiler_version,
                cache_identity: "",
                program: &program,
            })
            .unwrap();
            let error = decode_compile_artifact(&artifact, None).unwrap_err();
            if compiler_version.is_some() {
                assert!(error.to_string().contains("compiler version"));
            } else {
                assert!(error.to_string().contains("compilerVersion"));
            }
            let (_, replacement, cache_hit) =
                load_program(bundle(), Vec::new(), Some(&artifact)).unwrap();
            assert!(!cache_hit);
            assert!(replacement.is_some());
        }
    }

    #[test]
    fn recompiles_verified_artifact_from_another_project() {
        let (_, artifact, _) = load_program(bundle(), Vec::new(), None).unwrap();
        let artifact = artifact.expect("compiled artifact");
        let mut changed = bundle();
        changed.sources[0].text = "@MAIN\nRETURN 8\n".into();

        let (program, replacement, cache_hit) =
            load_program(changed, Vec::new(), Some(&artifact)).unwrap();
        assert!(!cache_hit);
        assert!(replacement.is_some());
        let cached = decode_compile_artifact(&artifact, None).unwrap();
        assert_ne!(program.program_id, cached.program_id);
    }

    #[test]
    fn applies_runtime_config_layers_before_project_csv() {
        let bundle = prepare_project(
            bundle(),
            vec![
                ProjectDataFile {
                    path: "CSV/_fixed.config".into(),
                    text: "SPキャラを使用する:YES\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "emuera.config".into(),
                    text: "_Rename.csvを利用する:YES\n_Replace.csvを利用する:NO\n内部で使用する東アジア言語:KOREAN\nSPキャラを使用する:NO\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/_default.config".into(),
                    text: "内部で使用する東アジア言語:JAPANESE\nWindow height:600\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "debug/debug.config".into(),
                    text: "Debug window width:640\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/_Replace.csv".into(),
                    text: "お金の単位,원\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/_Rename.csv".into(),
                    text: "original,alias\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/VarExt.csv".into(),
                    text: "SAVE_MAPS,save\nSTATIC_XMLS,static\n".into(),
                    layer: None,
                },
            ],
        )
        .unwrap();
        let config = bundle.project_config.unwrap();
        assert_eq!(config.east_asian_language, EastAsianLanguage::Korean);
        assert!(config.sp_characters);
        assert!(config.use_rename);
        assert!(!config.use_replace);
        assert_eq!(
            config.runtime_values.get("WindowY"),
            Some(&brera_core::ProjectConfigValue::Int(600))
        );
        assert_eq!(
            config.runtime_values.get("DebugWindowWidth"),
            Some(&brera_core::ProjectConfigValue::Int(640))
        );
        assert_eq!(config.money_label, "$");
        assert_eq!(bundle.renames.len(), 1);
        assert_eq!(bundle.extended_data.save_maps, ["save"]);
        assert_eq!(bundle.extended_data.static_xmls, ["static"]);
    }

    #[test]
    fn project_load_phases_resolve_cross_file_dependencies() {
        let bundle = prepare_project(
            bundle(),
            vec![
                ProjectDataFile {
                    path: "CSV/Chara7.csv".into(),
                    text: "NO,7\nABL,Skill,9\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/CUSTOM@2.csv".into(),
                    text: "3,CustomName\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/_Rename.csv".into(),
                    text: "FLAG:1,RenamedFlag\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/ABL.als".into(),
                    text: "1,Skill\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/ABL.csv".into(),
                    text: "0,Sense\n1,Technique\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "emuera.config".into(),
                    text: "_Rename.csvを利用する:YES\nERD機能を利用する:YES\n".into(),
                    layer: None,
                },
            ],
        )
        .unwrap();
        assert!(
            bundle.index_names.iter().any(|entry| {
                entry.variable == "ABL" && entry.name == "Skill" && entry.index == 1
            })
        );
        assert!(bundle.index_names.iter().any(|entry| {
            entry.variable == "CUSTOM" && entry.dimension == 1 && entry.name == "CustomName"
        }));
        let template = bundle.character_templates.first().unwrap();
        assert!(template.values.iter().any(|value| {
            value.name == "ABL"
                && value.indices == [1]
                && value.value == Some(brera_core::InitialValue::Int(9))
        }));
        assert!(
            bundle
                .renames
                .iter()
                .any(|rename| { rename.key == "[[RenamedFlag]]" && rename.value == "FLAG:1" })
        );
    }

    #[test]
    fn rejects_projects_requiring_a_newer_emuee_runtime() {
        let error = load_program(
            bundle(),
            vec![ProjectDataFile {
                path: "CSV/GameBase.csv".into(),
                text: "タイトル,Future\n動作に必要なEmueraのバージョン,1.825.0.0\n".into(),
                layer: None,
            }],
            None,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("CSV/GameBase.csv:2:1 [E_GAMEBASE_RUNTIME_VERSION]")
        );
    }

    #[test]
    fn rejects_mismatched_cdflag_project_dimensions() {
        let error = load_program(
            bundle(),
            vec![ProjectDataFile {
                path: "CSV/VariableSize.csv".into(),
                text: "CDFLAG,400,500\nCDFLAGNAME1,400\nCDFLAGNAME2,600\n".into(),
                layer: None,
            }],
            None,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("CSV/VariableSize.csv:1:1 [E_VARIABLE_SIZE_CDFLAG]")
        );
    }

    #[test]
    fn links_canonical_string_name_tables() {
        let mut source = bundle();
        source.sources[0].text =
            "@MAIN\nPRINTVL STR:Greeting\nPRINTVL SAVESTR:Summary\nRETURN\n".into();
        let (program, _, _) = load_program(
            source,
            vec![
                ProjectDataFile {
                    path: "CSV/STR.csv".into(),
                    text: "3,hello\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/STRNAME.csv".into(),
                    text: "3,Greeting\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/SAVESTR.csv".into(),
                    text: "4,Summary\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/JUEL.csv".into(),
                    text: "0,Must be ignored\n".into(),
                    layer: None,
                },
            ],
            None,
        )
        .unwrap();
        assert!(program.index_names.iter().any(|entry| {
            program.variables[entry.variable as usize] == "STR"
                && entry.name == "Greeting"
                && entry.index == 3
        }));
        assert!(program.index_names.iter().any(|entry| {
            program.variables[entry.variable as usize] == "SAVESTR"
                && entry.name == "Summary"
                && entry.index == 4
        }));
    }

    #[test]
    fn variable_size_trailing_fields_extend_named_index_ranges() {
        let mut source = bundle();
        source.sources[0].text = "@SYSTEM_TITLE\nPRINTV FLAG:Artifact\nRETURN\n".into();
        let result = load_program(
            source,
            vec![
                ProjectDataFile {
                    path: "CSV/VariableSize.csv".into(),
                    text: "FLAG,19000,; inline comment\n".into(),
                    layer: None,
                },
                ProjectDataFile {
                    path: "CSV/Flag.csv".into(),
                    text: "18001,Artifact,\n".into(),
                    layer: None,
                },
            ],
            None,
        );
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn preserves_character_template_and_file_numbers() {
        let (program, _, _) = load_program(
            bundle(),
            vec![ProjectDataFile {
                path: "CSV/Chara42.csv".into(),
                text: "NO,7\nNAME,Subject\n".into(),
                layer: None,
            }],
            None,
        )
        .unwrap();
        let template = program.character_templates.first().unwrap();
        assert_eq!(template.no, 7);
        assert_eq!(template.csv_no, 42);
    }

    #[test]
    fn decodes_legacy_text_slots_after_loading_a_project() {
        let (program, _, _) = load_program(bundle(), Vec::new(), None).unwrap();
        let vm = brera_vm::Vm::new(program);
        let mut lines = vec!["0", "0", "slot", "0"]
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for index in 0..60 {
            if index == 0 {
                lines.push("7".into());
            }
            lines.push("__FINISHED".into());
        }
        lines.push("__FINISHED".into());
        lines.push("__EMUERA_1808_STRAT__".into());
        lines.extend(std::iter::repeat_n("__EMU_SEPARATOR__".into(), 14));
        let marker = lines
            .iter()
            .position(|line| line == "__EMUERA_1808_STRAT__")
            .unwrap();
        let CodecDocument::Esav(base) = decode_codec(
            CodecFormat::Esav,
            format!("{}\r\n", lines[..marker].join("\r\n")).as_bytes(),
            Some(0),
            Some(&vm),
        )
        .unwrap() else {
            panic!("markerless legacy text slot was not decoded");
        };
        assert_eq!(base.description, "slot");
        let CodecDocument::Esav(document) = decode_codec(
            CodecFormat::Esav,
            format!("{}\r\n", lines.join("\r\n")).as_bytes(),
            Some(0),
            Some(&vm),
        )
        .unwrap() else {
            panic!("legacy text slot was not decoded");
        };
        assert_eq!(document.description, "slot");
        assert!(document.variables.iter().any(|entry| {
            entry.key == "DAY"
                && matches!(
                    &entry.value,
                    brera_codec::esav::Payload::IntArray { values, .. }
                        if values.first() == Some(&7)
                )
        }));
    }

    #[test]
    fn esav_conversion_rejects_isolated_utf16_surrogates() {
        let document = brera_vm::SaveDocument {
            legacy_text: false,
            code: 0,
            version: 0,
            description: String::new(),
            characters: Vec::new(),
            variables: vec![brera_vm::SaveEntry {
                key: "SAVESTR".into(),
                value: brera_vm::SavePayload::StringArray {
                    dimensions: vec![1],
                    values: vec![EraString::from_utf16([0xd83d])],
                },
            }],
            user_character_variables: Vec::new(),
        };
        assert!(brera_codec::game::document_from_save(&document, esav::SLOT).is_err());
    }

    #[test]
    fn encodes_configured_text_slots_after_loading_a_project() {
        let (program, _, _) = load_program(bundle(), Vec::new(), None).unwrap();
        let vm = brera_vm::Vm::new(program);
        let dimensions = vm
            .legacy_save_layout()
            .field("DAY", false)
            .unwrap()
            .dimensions
            .clone();
        let mut values = vec![0; dimensions.iter().map(|value| *value as usize).product()];
        values[0] = 7;
        let document = brera_codec::esav::Document {
            legacy_text: false,
            file_type: brera_codec::esav::SLOT,
            code: 0,
            version: 0,
            description: "slot".into(),
            characters: vec![],
            variables: vec![brera_codec::esav::Entry {
                key: "DAY".into(),
                value: brera_codec::esav::Payload::IntArray { dimensions, values },
            }],
            user_character_variables: Vec::new(),
        };
        let bytes =
            encode_codec(CodecDocument::Esav(document), true, true, true, Some(&vm)).unwrap();
        assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        let CodecDocument::Esav(decoded) =
            decode_codec(CodecFormat::Esav, &bytes, Some(0), Some(&vm)).unwrap()
        else {
            panic!("text slot was not decoded");
        };
        assert_eq!(decoded.description, "slot");
    }
}
