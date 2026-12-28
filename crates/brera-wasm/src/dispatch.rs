use super::protocol_generated::{
    CompileDiagnostic, CompileStats, ConsoleDisplay, SkippedFunctionDiagnostic,
};
use super::*;
use brera_core::Value;
use brera_vm::{HostRequest, HostResponse};
use std::borrow::Cow;

pub(crate) struct StreamedCompileState {
    pub(crate) session: StreamedCompileSession,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) cache_identity: Option<String>,
    pub(crate) reload: bool,
}

struct ProgramWire {
    diagnostics: Vec<CompileDiagnostic>,
    stats: CompileStats,
    skipped_functions: Vec<SkippedFunctionDiagnostic>,
    console_display: ConsoleDisplay,
    source_order: Vec<u32>,
}

fn restore_error(error: brera_vm::SnapshotError) -> Response {
    use brera_vm::SnapshotError;
    let mut message = error.to_string();
    if matches!(
        error,
        SnapshotError::Program
            | SnapshotError::Version(_)
            | SnapshotError::ContinuationFormat(_)
            | SnapshotError::ContinuationAbi(_)
    ) {
        message.push_str(
            ". Try the original Brera build, project and extensions, or load an in-game save.",
        );
    }
    Response::Error { message }
}

fn start_task(
    runtime: &mut Runtime,
    function: String,
    arguments: Vec<Value>,
    owned: bool,
) -> Response {
    let Some(vm) = runtime.vm.as_mut() else {
        return Response::Error {
            message: "runtime is not loaded".into(),
        };
    };
    let task = if owned {
        vm.take_async_task(&function, arguments)
    } else {
        vm.fork_async_task(&function, arguments)
    };
    match task {
        Ok(task) => {
            runtime.task = Some(task);
            runtime.task_terminal = None;
            Response::TaskStarted
        }
        Err(fault) => Response::TaskEvent {
            state: "fault".into(),
            value: None,
            fault: Some(fault),
        },
    }
}

fn wire_program(program: &Program) -> ProgramWire {
    ProgramWire {
        diagnostics: program.diagnostics.iter().map(wire_diagnostic).collect(),
        stats: wire_compile_stats(&program.compile_stats),
        skipped_functions: wire_skipped_functions(&program.skipped_functions),
        console_display: wire_console_display(&program.project_config),
        source_order: program.source_order.clone(),
    }
}

fn compile_failed(failure: CompileFailure) -> Response {
    Response::CompileFailed {
        diagnostics: failure.diagnostics.iter().map(wire_diagnostic).collect(),
        source_order: failure.source_order,
    }
}

fn loaded_response(
    runtime: &mut super::Runtime,
    program: Program,
    artifact: Option<Vec<u8>>,
    cache_hit: bool,
) -> Response {
    let ProgramWire {
        diagnostics,
        stats,
        skipped_functions,
        console_display,
        source_order,
    } = wire_program(&program);
    runtime.restore_transaction = None;
    runtime.streamed_compile = None;
    runtime.vm = Some(root_vm(program));
    runtime.clear_task();
    Response::Loaded {
        artifact: artifact.map(ByteBuf::from),
        cache_hit,
        console_display,
        diagnostics,
        stats,
        skipped_functions,
        source_order,
    }
}

fn reloaded_response(
    runtime: &mut super::Runtime,
    program: Program,
    artifact: Option<Vec<u8>>,
    cache_hit: bool,
) -> Response {
    if runtime.restore_transaction.is_some() {
        return Response::Error {
            message: "runtime state is in transition".into(),
        };
    }
    let ProgramWire {
        diagnostics,
        stats,
        skipped_functions,
        console_display,
        source_order,
    } = wire_program(&program);
    let artifact = artifact.map(ByteBuf::from);
    let Some(vm) = runtime.vm.as_ref() else {
        return Response::Error {
            message: "runtime is not loaded".into(),
        };
    };
    match vm.prepare_hot_reload(program) {
        Ok(candidate) => {
            let transaction_id = runtime.next_restore_transaction_id;
            runtime.next_restore_transaction_id = transaction_id.checked_add(1).unwrap_or(1);
            runtime.restore_transaction = Some(crate::RestoreTransaction {
                kind: crate::TransactionKind::Reload,
                id: transaction_id,
                candidate: Some(candidate),
                old_vm: None,
                old_task: None,
                old_task_terminal: None,
            });
            Response::ReloadPrepared {
                transaction_id,
                artifact,
                cache_hit,
                console_display,
                diagnostics,
                stats,
                skipped_functions,
                source_order,
            }
        }
        Err(error) => Response::ReloadRejected {
            reason: error.to_string(),
            issues: wire_reload_issues(&error),
            artifact,
            cache_hit,
            diagnostics,
            stats,
            skipped_functions,
            source_order,
        },
    }
}

fn start_streamed_compile(
    runtime: &mut super::Runtime,
    bundle: ProgramBundle,
    sources: Vec<CompileSourceDescriptor>,
    data_files: Vec<ProjectDataFile>,
    cache_identity: Option<String>,
    reload: bool,
) -> Response {
    if runtime.streamed_compile.is_some() {
        return Response::Error {
            message: "streamed compile is already pending".into(),
        };
    }
    let (session, diagnostics) = match prepare_streamed_session(bundle, sources, data_files) {
        Ok(value) => value,
        Err(LoadProgramError::Compile(failure)) => return compile_failed(failure),
        Err(error) => {
            return Response::Error {
                message: error.to_string(),
            };
        }
    };
    let state = StreamedCompileState {
        session,
        diagnostics,
        cache_identity,
        reload,
    };
    runtime.streamed_compile = Some(state);
    next_streamed_source_or_finish(runtime)
}

pub(crate) fn continue_streamed_compile(
    runtime: &mut super::Runtime,
    index: usize,
    text: &str,
) -> Response {
    let Some(state) = runtime.streamed_compile.as_mut() else {
        return Response::Error {
            message: "streamed compile is not pending".into(),
        };
    };
    if let Err(mut diagnostics) = state.session.supply_source(index, text) {
        let source_order = state.session.source_order();
        diagnostics.splice(0..0, std::mem::take(&mut state.diagnostics));
        runtime.streamed_compile = None;
        return compile_failed(CompileFailure {
            diagnostics,
            source_order,
        });
    }
    next_streamed_source_or_finish(runtime)
}

fn next_streamed_source_or_finish(runtime: &mut super::Runtime) -> Response {
    let Some(state) = runtime.streamed_compile.as_mut() else {
        return Response::Error {
            message: "streamed compile is not pending".into(),
        };
    };
    match state.session.next_source_request() {
        Ok(Some(request)) => Response::CompileSource {
            index: request.index as u32,
        },
        Ok(None) => finish_streamed_compile(runtime),
        Err(mut diagnostics) => {
            let source_order = state.session.source_order();
            diagnostics.splice(0..0, std::mem::take(&mut state.diagnostics));
            runtime.streamed_compile = None;
            compile_failed(CompileFailure {
                diagnostics,
                source_order,
            })
        }
    }
}

fn finish_streamed_compile(runtime: &mut super::Runtime) -> Response {
    let Some(state) = runtime.streamed_compile.take() else {
        return Response::Error {
            message: "streamed compile is not pending".into(),
        };
    };
    let (program, artifact) = match finish_streamed_session(
        state.session,
        state.diagnostics,
        state.cache_identity.as_deref(),
        false,
    ) {
        Ok(value) => value,
        Err(LoadProgramError::Compile(failure)) => return compile_failed(failure),
        Err(error) => {
            return Response::Error {
                message: error.to_string(),
            };
        }
    };
    if state.reload {
        return reloaded_response(runtime, program, artifact, false);
    }
    loaded_response(runtime, program, artifact, false)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
unsafe extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
    #[cfg(feature = "vm-profile")]
    #[wasm_bindgen(js_namespace = console, js_name = debug)]
    fn profile_log(message: &str);
}

fn timing_now(enabled: bool) -> f64 {
    if !enabled {
        return 0.0;
    }
    #[cfg(target_arch = "wasm32")]
    {
        performance_now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        0.0
    }
}

fn load_artifact(
    runtime: &mut super::Runtime,
    identity: &str,
    artifact: &[u8],
    reload: bool,
) -> Response {
    let start = timing_now(runtime.artifact_timing_enabled);
    let result = decode_compile_artifact(artifact, Some(identity));
    let decoded = timing_now(runtime.artifact_timing_enabled);
    match result {
        Ok(program) => {
            let valid = verify_program(&program).is_empty();
            let verified = timing_now(runtime.artifact_timing_enabled);
            let response = if !valid {
                Response::Error {
                    message: "cached program failed bytecode verification".into(),
                }
            } else if reload {
                reloaded_response(runtime, program, None, true)
            } else {
                loaded_response(runtime, program, None, true)
            };
            let installed = timing_now(runtime.artifact_timing_enabled);
            if runtime.artifact_timing_enabled {
                runtime.artifact_timing.extend([
                    decoded - start,
                    verified - decoded,
                    installed - verified,
                ]);
            }
            response
        }
        Err(error) => {
            if runtime.artifact_timing_enabled {
                runtime.artifact_timing.extend([decoded - start, 0.0, 0.0]);
            }
            Response::Error {
                message: error.to_string(),
            }
        }
    }
}

#[cfg(all(feature = "vm-profile", target_arch = "wasm32"))]
fn run(vm: &mut Vm, budget: u32) -> VmEvent {
    let event = vm.run_profiled(budget, performance_now);
    if matches!(
        event,
        VmEvent::NeedInput { .. } | VmEvent::Halt { .. } | VmEvent::Fault { .. }
    ) {
        profile_log(&vm.take_profile());
        profile_log(&vm.take_search_profile());
    }
    event
}

#[cfg(not(all(feature = "vm-profile", target_arch = "wasm32")))]
fn run(vm: &mut Vm, budget: u32) -> VmEvent {
    vm.run(budget)
}

fn resume_host(vm: &mut Vm, id: u64, response: HostResponse) -> Response {
    let event = match vm.resume_host(id, response) {
        Ok(()) => run(vm, 1),
        Err(fault) => VmEvent::Fault { fault },
    };
    Response::Event { event }
}

fn decode_file(vm: &Vm, id: u64, response: HostResponse) -> HostResponse {
    let HostResponse::File { data } = response else {
        return response;
    };
    let file_type = match vm.pending_host_request(id) {
        Some(HostRequest::ReadSaveData { .. }) => 0,
        Some(HostRequest::ReadGlobalData { .. }) => 1,
        Some(HostRequest::ReadDataFile { file_type, .. }) => *file_type,
        _ => return HostResponse::File { data },
    };
    match data
        .as_deref()
        .map(|bytes| codec::decode_save_document(bytes, file_type, None, Some(vm)))
        .transpose()
    {
        Ok(document) => HostResponse::SaveData { document },
        Err(error) => HostResponse::Error {
            message: error.to_string(),
        },
    }
}

// The VM retains the original host wait. Only the player-facing event carries raw bytes.
fn save_file_request(
    vm: &Vm,
    request: HostRequest,
) -> Result<HostRequest, brera_codec::CodecError> {
    let (path, document, file_type, binary, compressed, utf8) = match request {
        HostRequest::ReadSaveData { path }
        | HostRequest::ReadGlobalData { path }
        | HostRequest::ReadDataFile { path, .. } => return Ok(HostRequest::ReadFile { path }),
        HostRequest::WriteSaveData {
            path,
            document,
            binary,
            compressed,
            utf8,
        } => (path, document, 0, binary, compressed, utf8),
        HostRequest::WriteDataFile {
            path,
            document,
            file_type,
            binary,
            compressed,
            utf8,
        } => (path, document, file_type, binary, compressed, utf8),
        other => return Ok(other),
    };
    let data = codec::encode_save_document(
        Cow::Borrowed(&document),
        file_type,
        compressed,
        !binary,
        utf8,
        Some(vm),
    )?;
    Ok(HostRequest::WriteFile { path, data })
}

pub(crate) fn dispatch(runtime: &mut super::Runtime, bytes: &[u8], save_files: bool) -> Vec<u8> {
    runtime.artifact_timing.clear();
    let started = timing_now(runtime.artifact_timing_enabled);
    let packet = match brera_codec::decode_packet_borrowed::<RequestPacket<'_>>(bytes) {
        Ok(packet) => packet,
        Err(error) => {
            return encode(&Response::Error {
                message: error.to_string(),
            });
        }
    };
    if runtime.artifact_timing_enabled {
        runtime.artifact_timing.push(timing_now(true) - started);
    }
    if packet.protocol != PROTOCOL_VERSION {
        return encode(&Response::Error {
            message: format!(
                "protocol mismatch: expected {PROTOCOL_VERSION}, received {}",
                packet.protocol
            ),
        });
    }
    let request = packet.request;
    if runtime.restore_transaction.is_some()
        && matches!(
            &request,
            Request::Reload { .. }
                | Request::ReloadStreamed { .. }
                | Request::ReloadArtifact { .. }
        )
    {
        return encode(&Response::Error {
            message: "runtime state is in transition".into(),
        });
    }
    if matches!(
        &request,
        Request::Load { .. } | Request::LoadStreamed { .. } | Request::LoadArtifact { .. }
    ) && let Some(mut transaction) = runtime.restore_transaction.take()
        && let Some(old_vm) = transaction.old_vm.take()
    {
        runtime.vm = Some(old_vm);
        runtime.task = transaction.old_task.take();
        runtime.task_terminal = transaction.old_task_terminal.take();
    }
    if matches!(
        &request,
        Request::Load { .. }
            | Request::LoadArtifact { .. }
            | Request::Reload { .. }
            | Request::ReloadArtifact { .. }
    ) {
        runtime.streamed_compile = None;
    }
    let response = match request {
        Request::PrepareProject { bundle, data_files } => {
            match prepare_project_config(*bundle, data_files) {
                Ok(bundle) => {
                    let config = bundle.project_config.unwrap_or_default();
                    Response::ProjectPrepared {
                        load_label: project_load_label(&config),
                        console_display: wire_console_display(&config),
                    }
                }
                Err(error) => Response::Error { message: error },
            }
        }
        Request::Load {
            bundle,
            data_files,
            cache_identity,
            cached_program,
        } => match load_program_deferred(
            *bundle,
            data_files,
            cache_identity.as_deref(),
            cached_program.as_ref().map(|data| data.as_slice()),
        ) {
            Ok((program, artifact, cache_hit)) => {
                loaded_response(runtime, program, artifact, cache_hit)
            }
            Err(LoadProgramError::Compile(failure)) => compile_failed(failure),
            Err(error) => Response::Error {
                message: error.to_string(),
            },
        },
        Request::LoadStreamed {
            bundle,
            sources,
            data_files,
            cache_identity,
        } => start_streamed_compile(runtime, *bundle, sources, data_files, cache_identity, false),
        Request::LoadArtifact {
            cache_identity,
            artifact,
        } => load_artifact(runtime, &cache_identity, artifact.as_ref(), false),
        Request::Reload {
            bundle,
            data_files,
            cache_identity,
            cached_program,
        } => match load_program_deferred(
            *bundle,
            data_files,
            cache_identity.as_deref(),
            cached_program.as_ref().map(|data| data.as_slice()),
        ) {
            Ok((program, artifact, cache_hit)) => {
                reloaded_response(runtime, program, artifact, cache_hit)
            }
            Err(LoadProgramError::Compile(failure)) => compile_failed(failure),
            Err(error) => Response::Error {
                message: error.to_string(),
            },
        },
        Request::ReloadStreamed {
            bundle,
            sources,
            data_files,
            cache_identity,
        } => start_streamed_compile(runtime, *bundle, sources, data_files, cache_identity, true),
        Request::ReloadArtifact {
            cache_identity,
            artifact,
        } => load_artifact(runtime, &cache_identity, artifact.as_ref(), true),
        Request::Run {
            budget,
            jit_enabled: _jit_enabled,
        } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| {
                #[cfg(target_arch = "wasm32")]
                vm.set_jit_enabled(_jit_enabled.unwrap_or_default());
                Response::Event {
                    event: run(vm, budget),
                }
            },
        ),
        Request::Artifact {
            cache_identity,
            part,
        } => runtime.vm.as_ref().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match part.map_or_else(
                || encode_compile_artifact(vm.program(), &cache_identity),
                |part| compile::encode_artifact_part(vm.program(), &cache_identity, part as usize),
            ) {
                Ok(data) => Response::Bytes {
                    data: ByteBuf::from(data),
                },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            },
        ),
        Request::Input {
            generation,
            value,
            mouse_button,
            modifiers,
            map_color,
            selected_text,
            message_skip,
            echo,
        } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| {
                let result = vm.resume_input_with_mouse_echo(
                    generation,
                    value,
                    mouse_button.map(|button| brera_vm::MouseInput {
                        button,
                        modifiers: modifiers.unwrap_or(0),
                        map_color: map_color.unwrap_or(-1),
                        selected_text,
                    }),
                    echo,
                );
                match result {
                    Ok(()) => {
                        vm.set_macro_message_skip(message_skip.unwrap_or(false));
                        Response::Event { event: run(vm, 1) }
                    }
                    Err(error) => Response::Error {
                        message: error.message.into(),
                    },
                }
            },
        ),
        Request::ClearMacroMessageSkip => {
            if runtime.restore_transaction.is_some() || runtime.streamed_compile.is_some() {
                Response::Error {
                    message: "runtime state is in transition".into(),
                }
            } else if let Some(vm) = runtime.vm.as_mut() {
                vm.clear_macro_message_skip();
                Response::Empty
            } else {
                Response::Error {
                    message: "runtime is not loaded".into(),
                }
            }
        }
        Request::PrimitiveInput {
            generation,
            event_type,
            value,
            x,
            y,
            map_color,
            button_value,
            button_text,
        } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.resume_primitive_input(
                generation,
                PrimitiveInput {
                    event_type,
                    value,
                    x,
                    y,
                    map_color,
                    button_value,
                    button_text,
                },
            ) {
                Ok(()) => Response::Event { event: run(vm, 1) },
                Err(error) => Response::Error {
                    message: error.message.into(),
                },
            },
        ),
        Request::Hotkey { key_data } => runtime.vm.as_ref().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.resolve_hotkey(key_data) {
                Ok(value) => Response::Hotkey {
                    available: vm.hotkey_available(),
                    value,
                },
                Err(error) => Response::Error {
                    message: format!("{}: {}", error.code, error.message),
                },
            },
        ),
        Request::Timeout { generation } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.resume_timeout(generation) {
                Ok(()) => Response::Event { event: run(vm, 1) },
                Err(error) => Response::Error {
                    message: error.message.into(),
                },
            },
        ),
        Request::HostResponse { id, response } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| {
                let response = if save_files {
                    decode_file(vm, id, response)
                } else {
                    response
                };
                resume_host(vm, id, response)
            },
        ),
        Request::Inspect {
            targets,
            variable_page,
        } => runtime.vm.as_ref().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| {
                let (variables, mutation_targets, has_more_variables) = match variable_page {
                    Some((offset, limit, filters)) => {
                        let (rows, more) =
                            vm.inspect_page(offset as usize, limit as usize, &filters);
                        let mutations = vm.inspect_page_mutation_targets(&rows);
                        (rows, mutations, Some(more))
                    }
                    None => (vm.inspect(), vm.inspect_mutation_targets(), None),
                };
                Response::Inspection {
                    read_only_variables: Some(vm.inspect_read_only(&variables)),
                    variables,
                    has_more_variables,
                    mutation_targets,
                    target_values: targets.map(|targets| {
                        targets
                            .into_iter()
                            .map(|name| {
                                let value = vm.inspect_variable(&name);
                                (name, value)
                            })
                            .collect()
                    }),
                    frames: vm.inspect_frames(),
                    sources: vm.inspect_sources(),
                    source_order: vm.program().source_order.clone(),
                    approximations: vm
                        .inspect_approximations()
                        .into_iter()
                        .map(|event| ApproximationEvent {
                            builtin: event.builtin,
                            reason: event.reason,
                            span: event.span,
                            count: event.count,
                        })
                        .collect(),
                    execution: {
                        let summary = vm.inspect_execution();
                        ExecutionSummary {
                            functions: summary.functions,
                            builtins: summary.builtins,
                            special_capabilities: summary.special_capabilities,
                        }
                    },
                }
            },
        ),
        Request::Evaluate { expression } => runtime.vm.as_ref().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.evaluate_expression(&expression) {
                Ok(value) => Response::Evaluation { value },
                Err(fault) => Response::EvaluationFailed { fault },
            },
        ),
        Request::MutateVariables { changes } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.mutate_variables(&changes) {
                Ok(()) => Response::VariablesMutated,
                Err(fault) => Response::Error {
                    message: format!("[{}] {}", fault.code, fault.message),
                },
            },
        ),
        Request::DebugConfigure { breakpoints } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| Response::DebugConfigured {
                breakpoints: vm.configure_debugger(breakpoints),
            },
        ),
        Request::DebugCommand { command } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.debug_command(command) {
                Ok(()) => Response::DebugCommandAccepted,
                Err(fault) => Response::Error {
                    message: format!("[{}] {}", fault.code, fault.message),
                },
            },
        ),
        Request::InitializeHostVariables { changes } => runtime.vm.as_mut().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match vm.initialize_host_variables(&changes) {
                Ok(()) => Response::HostVariablesInitialized,
                Err(fault) => Response::Error {
                    message: format!("[{}] {}", fault.code, fault.message),
                },
            },
        ),
        Request::Snapshot => runtime.vm.as_ref().map_or_else(
            || Response::Error {
                message: "runtime is not loaded".into(),
            },
            |vm| match quick::encode_vm(vm) {
                Ok(data) => Response::Bytes {
                    data: ByteBuf::from(data),
                },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            },
        ),
        Request::Restore { data, debug_pause } => (|| -> Response {
            let Some(vm) = runtime.vm.as_mut() else {
                return Response::Error {
                    message: "runtime is not loaded".into(),
                };
            };
            let snapshot = match quick::decode(&data) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    return Response::Error {
                        message: error.to_string(),
                    };
                }
            };
            drop(data);
            let mut restored = match vm.prepare_snapshot(snapshot) {
                Ok(restored) => restored,
                Err(error) => return restore_error(error),
            };
            if let Some(event) = debug_pause
                && !restored.restore_debug_pause(event)
            {
                return Response::Error {
                    message: "debugger pause does not match the restored runtime".into(),
                };
            }
            let event = restored.restore_event();
            *vm = restored;
            runtime.task = None;
            runtime.task_terminal = None;
            Response::Restored { event }
        })(),
        Request::RestorePrepare { data } => (|| -> Response {
            if runtime.restore_transaction.is_some() {
                return Response::Error {
                    message: "restore transaction is already pending".into(),
                };
            }
            let Some(vm) = runtime.vm.as_ref() else {
                return Response::Error {
                    message: "runtime is not loaded".into(),
                };
            };
            let snapshot = match quick::decode(&data) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    return Response::Error {
                        message: error.to_string(),
                    };
                }
            };
            drop(data);
            let candidate = match vm.prepare_snapshot(snapshot) {
                Ok(candidate) => candidate,
                Err(error) => return restore_error(error),
            };
            let transaction_id = runtime.next_restore_transaction_id;
            runtime.next_restore_transaction_id = transaction_id.checked_add(1).unwrap_or(1);
            runtime.restore_transaction = Some(crate::RestoreTransaction {
                kind: crate::TransactionKind::Restore,
                id: transaction_id,
                candidate: Some(candidate),
                old_vm: None,
                old_task: None,
                old_task_terminal: None,
            });
            Response::RestorePrepared { transaction_id }
        })(),
        Request::RestoreCommit { transaction_id } | Request::ReloadCommit { transaction_id } => {
            (|| -> Response {
                let kind = if matches!(&request, Request::ReloadCommit { .. }) {
                    crate::TransactionKind::Reload
                } else {
                    crate::TransactionKind::Restore
                };
                let Some(transaction) = runtime.restore_transaction.as_mut() else {
                    return Response::Error {
                        message: "restore transaction is not prepared".into(),
                    };
                };
                if transaction.id != transaction_id || transaction.kind != kind {
                    return Response::Error {
                        message: "restore transaction id does not match".into(),
                    };
                }
                if transaction.old_vm.is_some() {
                    return Response::Error {
                        message: "restore transaction is already committed".into(),
                    };
                }
                let Some(candidate) = transaction.candidate.take() else {
                    return Response::Error {
                        message: "restore transaction candidate is missing".into(),
                    };
                };
                let Some(old_vm) = runtime.vm.take() else {
                    transaction.candidate = Some(candidate);
                    return Response::Error {
                        message: "runtime is not loaded".into(),
                    };
                };
                transaction.old_vm = Some(old_vm);
                transaction.old_task = runtime.task.take();
                transaction.old_task_terminal = runtime.task_terminal.take();
                runtime.vm = Some(candidate);
                if kind == crate::TransactionKind::Reload {
                    Response::ReloadCommitted
                } else {
                    Response::RestoreCommitted
                }
            })()
        }
        Request::RestoreFinalize { transaction_id }
        | Request::ReloadFinalize { transaction_id } => (|| -> Response {
            let kind = if matches!(&request, Request::ReloadFinalize { .. }) {
                crate::TransactionKind::Reload
            } else {
                crate::TransactionKind::Restore
            };
            let Some(transaction) = runtime.restore_transaction.take() else {
                return Response::Error {
                    message: "restore transaction is not pending".into(),
                };
            };
            if transaction.id != transaction_id || transaction.kind != kind {
                runtime.restore_transaction = Some(transaction);
                return Response::Error {
                    message: "restore transaction id does not match".into(),
                };
            }
            if transaction.old_vm.is_none() || transaction.candidate.is_some() {
                runtime.restore_transaction = Some(transaction);
                return Response::Error {
                    message: "restore transaction is not committed".into(),
                };
            }
            if kind == crate::TransactionKind::Reload {
                Response::ReloadFinalized
            } else {
                let event = runtime.vm.as_ref().and_then(Vm::restore_event);
                Response::Restored { event }
            }
        })(),
        Request::RestoreAbort { transaction_id } | Request::ReloadAbort { transaction_id } => {
            (|| -> Response {
                let kind = if matches!(&request, Request::ReloadAbort { .. }) {
                    crate::TransactionKind::Reload
                } else {
                    crate::TransactionKind::Restore
                };
                let Some(mut transaction) = runtime.restore_transaction.take() else {
                    return Response::Error {
                        message: "restore transaction is not pending".into(),
                    };
                };
                if transaction.id != transaction_id || transaction.kind != kind {
                    runtime.restore_transaction = Some(transaction);
                    return Response::Error {
                        message: "restore transaction id does not match".into(),
                    };
                }
                if let Some(old_vm) = transaction.old_vm.take() {
                    runtime.vm = Some(old_vm);
                    runtime.task = transaction.old_task.take();
                    runtime.task_terminal = transaction.old_task_terminal.take();
                }
                if kind == crate::TransactionKind::Reload {
                    Response::ReloadAborted
                } else {
                    Response::RestoreAborted
                }
            })()
        }
        Request::CompileSource { index, text } => {
            continue_streamed_compile(runtime, index as usize, &text)
        }
        Request::CompileAbort => {
            runtime.streamed_compile = None;
            Response::Error {
                message: "compile aborted".into(),
            }
        }
        Request::TaskStart {
            function,
            arguments,
        } => start_task(runtime, function, arguments, false),
        Request::TaskStartOwned {
            function,
            arguments,
        } => start_task(runtime, function, arguments, true),
        Request::TaskRun {
            budget,
            jit_enabled: _jit_enabled,
        } => {
            let event = runtime.task.as_mut().map(|task| {
                #[cfg(target_arch = "wasm32")]
                task.set_jit_enabled(_jit_enabled.unwrap_or_default());
                task.run(budget)
            });
            runtime.wire_task_event(event)
        }
        Request::TaskHostResponse { id, response } => match runtime.task.as_mut() {
            Some(task) => match task.resume_host(id, response) {
                Ok(()) => {
                    let event = task.run(1);
                    runtime.wire_task_event(Some(event))
                }
                Err(fault) if task.is_terminal() => {
                    runtime.wire_task_event(Some(AsyncTaskEvent::Fault(fault)))
                }
                Err(fault) => Response::TaskEvent {
                    state: "fault".into(),
                    value: None,
                    fault: Some(fault),
                },
            },
            None => runtime.wire_task_event(None),
        },
        Request::TaskCancel => {
            let event = runtime.task.as_mut().map(|task| {
                if task.cancel() {
                    AsyncTaskEvent::Cancelled
                } else {
                    task.run(1)
                }
            });
            runtime.wire_task_event(event)
        }
        Request::CodecDecode {
            format,
            data,
            expected_file_type,
        } => {
            let result = decode_codec(format, &data, expected_file_type, runtime.vm.as_ref());
            match result {
                Ok(document) => Response::CodecDocument { document },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            }
        }
        Request::CodecEncode {
            document,
            compressed,
            legacy_text,
            utf8,
        } => {
            let result = encode_codec(
                document,
                compressed,
                legacy_text.unwrap_or(false),
                utf8.unwrap_or(true),
                runtime.vm.as_ref(),
            );
            match result {
                Ok(data) => Response::Bytes {
                    data: ByteBuf::from(data),
                },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            }
        }
        Request::DecodeSaveHeader {
            data,
            expected_file_type,
            legacy_encoding,
        } => {
            match codec::decode_save_header(&data, expected_file_type, legacy_encoding.as_deref()) {
                Ok(document) => Response::SaveDocument { document },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            }
        }
        Request::DecodeSaveDocument {
            data,
            expected_file_type,
            legacy_encoding,
        } => {
            match codec::decode_save_document(
                &data,
                expected_file_type,
                legacy_encoding.as_deref(),
                runtime.vm.as_ref(),
            ) {
                Ok(document) => Response::SaveDocument { document },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            }
        }
        Request::EncodeSaveDocument {
            document,
            file_type,
            compressed,
            legacy_text,
            utf8,
        } => {
            match codec::encode_save_document(
                Cow::Owned(document),
                file_type,
                compressed,
                legacy_text,
                utf8,
                runtime.vm.as_ref(),
            ) {
                Ok(data) => Response::Bytes {
                    data: ByteBuf::from(data),
                },
                Err(error) => Response::Error {
                    message: error.to_string(),
                },
            }
        }
        Request::Stop => {
            runtime.restore_transaction = None;
            runtime.streamed_compile = None;
            runtime.vm = None;
            runtime.clear_task();
            Response::Stopped
        }
    };
    if save_files
        && let Some(vm) = runtime.vm.as_mut()
        && let Response::Event {
            event: VmEvent::HostRequest { id, request },
        } = response
    {
        return encode(&match save_file_request(vm, request) {
            Ok(request) => Response::Event {
                event: VmEvent::HostRequest { id, request },
            },
            Err(error) => resume_host(
                vm,
                id,
                HostResponse::Error {
                    message: error.to_string(),
                },
            ),
        });
    }
    encode(&response)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use serde::Serialize;

    use super::{PROTOCOL_VERSION, Request, RequestPacket};

    #[derive(Serialize)]
    struct Packet<T> {
        protocol: u32,
        request: T,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Artifact<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        cache_identity: &'static str,
        #[serde(with = "serde_bytes")]
        artifact: &'a [u8],
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ArrayArtifact {
        #[serde(rename = "type")]
        kind: &'static str,
        cache_identity: &'static str,
        artifact: Vec<u8>,
    }

    #[test]
    fn artifact_request_borrows_bytes_and_rejects_trailing_data() {
        for kind in ["loadArtifact", "reloadArtifact"] {
            let bytes = brera_codec::encode_packet(&Packet {
                protocol: PROTOCOL_VERSION,
                request: Artifact {
                    kind,
                    cache_identity: "key",
                    artifact: &[0, 1, 255],
                },
            })
            .unwrap();
            let packet: RequestPacket<'_> = brera_codec::decode_packet_borrowed(&bytes).unwrap();
            match packet.request {
                Request::LoadArtifact { artifact, .. }
                | Request::ReloadArtifact { artifact, .. } => {
                    assert!(matches!(artifact, Cow::Borrowed(&[0, 1, 255])));
                    assert!(bytes.as_ptr_range().contains(&artifact.as_ptr()));
                }
                _ => panic!("unexpected request"),
            }
            for marker in 0..=u8::MAX {
                let mut trailing = bytes.clone();
                trailing.push(marker);
                assert!(
                    brera_codec::decode_packet_borrowed::<RequestPacket<'_>>(&trailing).is_err()
                );
            }
            let bytes = brera_codec::encode_packet(&Packet {
                protocol: PROTOCOL_VERSION,
                request: ArrayArtifact {
                    kind,
                    cache_identity: "key",
                    artifact: vec![0, 1, 255],
                },
            })
            .unwrap();
            let packet: RequestPacket<'_> = brera_codec::decode_packet_borrowed(&bytes).unwrap();
            match packet.request {
                Request::LoadArtifact { artifact, .. }
                | Request::ReloadArtifact { artifact, .. } => {
                    assert_eq!(artifact.as_ref(), &[0, 1, 255]);
                }
                _ => panic!("unexpected request"),
            }
        }
    }
}
