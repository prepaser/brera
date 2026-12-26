use super::*;
use serde::ser::{SerializeSeq, SerializeStruct};
use std::borrow::Cow;

macro_rules! fields {
    ($serializer:expr, [$($condition:expr => $extra_name:literal: $extra_value:expr),* $(,)?], $($name:literal: $value:expr),+ $(,)?) => {{
        let mut state = $serializer.serialize_struct(
            "SnapshotView",
            [$($name),+].len() $(+ usize::from($condition))*,
        )?;
        $(state.serialize_field($name, &$value)?;)+
        $(if $condition { state.serialize_field($extra_name, &$extra_value)?; })*
        state.end()
    }};
    ($serializer:expr, $($name:literal: $value:expr),+ $(,)?) => {{
        let mut state = $serializer.serialize_struct("SnapshotView", [$($name),+].len())?;
        $(state.serialize_field($name, &$value)?;)+
        state.end()
    }};
}

struct Sequence<I>(I);

impl<I> Serialize for Sequence<I>
where
    I: Iterator + ExactSizeIterator + Clone,
    I::Item: Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

pub(super) struct SnapshotView<'a>(pub(super) &'a Vm);

#[derive(Serialize)]
struct IndexedRef<'a> {
    variable: VariableId,
    indices: &'a [i64],
    value: &'a Value,
}

#[derive(Serialize)]
struct SparseDefaultRef<'a> {
    variable: VariableId,
    indices: Vec<i64>,
    dimensions: &'a [u32],
    value: &'a Value,
}

impl Serialize for SnapshotView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let vm = self.0;
        let version = SNAPSHOT_VERSION;
        let variable_count = vm.data.variables.len();
        let compatibility = vm.metadata.compatibility(&vm.program);
        let output_valid = vm.output.within_snapshot_budget(
            super::super::MAX_SNAPSHOT_OUTPUT_OPS,
            super::super::MAX_SNAPSHOT_BUTTON_VALUES,
            super::super::MAX_SNAPSHOT_OUTPUT_TEXT_BYTES,
        );
        if vm.call_stack.len() > super::super::MAX_SNAPSHOT_CALL_STACK || !output_valid {
            return Err(serde::ser::Error::custom(
                super::super::SnapshotError::Malformed("snapshot budget"),
            ));
        }
        let omit_dynamic_strings = vm.omit_dynamic_strings_for_snapshot();
        if !omit_dynamic_strings {
            super::super::validate_runtime_string_budget(
                vm.dynamic_strings
                    .iter_values()
                    .skip(vm.program.strings.len())
                    .map(String::as_str),
            )
            .map_err(serde::ser::Error::custom)?;
        }
        let compacted = compacted_variables(
            &vm.data.dense_variables,
            &vm.call_stack,
            vm.data
                .reference_storages
                .values()
                .map(|storage| &storage.frame),
            vm.data.indexed_variables.iter().map(|(id, _, _)| id),
            &vm.program,
        );
        let dense = vm
            .data
            .dense_variables
            .iter()
            .enumerate()
            .filter(|(variable, _)| !compacted.contains(&(*variable as VariableId)))
            .filter_map(|(_, values)| values.as_ref())
            .flatten()
            .chain(
                vm.call_stack
                    .iter()
                    .flat_map(|frame| &frame.frame_state)
                    .chain(
                        vm.data
                            .reference_storages
                            .values()
                            .map(|storage| &storage.frame),
                    )
                    .filter(|state| !compacted.contains(&state.variable))
                    .filter_map(|state| state.dense.as_ref())
                    .flatten(),
            )
            .chain(
                super::super::pending_frame_initializer_continuations(&vm.pending_expressions)
                    .map(|(call, _)| call)
                    .flat_map(|call| match call {
                        FrameInitializationCall::Statement { frame_state, .. }
                        | FrameInitializationCall::Expression { frame_state, .. }
                        | FrameInitializationCall::Dispatch { frame_state, .. } => {
                            frame_state.as_slice()
                        }
                        FrameInitializationCall::Startup { .. } => &[],
                    })
                    .filter_map(|state| state.dense.as_ref())
                    .flatten(),
            );
        super::super::validate_dense_snapshot_budget(dense).map_err(serde::ser::Error::custom)?;
        let reset_global = |variable: VariableId| {
            compacted.contains(&variable) && vm.data.dense_variables[variable as usize].is_some()
        };
        let mut indexed = vm
            .data
            .indexed_variables
            .iter()
            .map(|(variable, indices, value)| IndexedRef {
                variable,
                indices,
                value,
            })
            .collect::<Vec<_>>();
        indexed.sort_unstable_by(|a, b| {
            a.variable
                .cmp(&b.variable)
                .then_with(|| a.indices.cmp(b.indices))
        });
        let mut sparse_defaults = vm
            .data
            .sparse_defaults
            .iter()
            .filter(|(variable, _, _, _)| !reset_global(*variable))
            .map(
                |(variable, character, dimensions, value)| SparseDefaultRef {
                    variable,
                    indices: character.into_iter().collect(),
                    dimensions,
                    value,
                },
            )
            .collect::<Vec<_>>();
        sparse_defaults.sort_by(|a, b| {
            a.variable
                .cmp(&b.variable)
                .then_with(|| a.indices.cmp(&b.indices))
        });
        let mut references = vm
            .data
            .reference_bindings
            .iter()
            .map(|(variable, target)| ReferenceBinding {
                variable: *variable,
                target: *target,
            })
            .collect::<Vec<_>>();
        references.sort_unstable_by_key(|binding| binding.variable);
        let mut reference_storage_bindings = vm
            .data
            .reference_storage_bindings
            .iter()
            .map(|(variable, storage)| ReferenceStorageBinding {
                variable: *variable,
                storage: *storage,
            })
            .collect::<Vec<_>>();
        reference_storage_bindings.sort_unstable_by_key(|binding| binding.variable);
        let mut reference_storages = vm
            .data
            .reference_storages
            .iter()
            .map(|(id, storage)| ReferenceStorageView {
                id: *id,
                state: &storage.frame,
                compact: compacted.contains(&storage.frame.variable),
            })
            .collect::<Vec<_>>();
        reference_storages.sort_unstable_by_key(|storage| storage.id);
        let SnapshotWaits {
            waiting,
            input_generation,
            host_wait,
            host_generation,
            pending_event,
        } = vm.snapshot_waits(true);
        let (map_generations, table_generations) = vm.receiver_generation_references();
        let retired_maps = vm
            .data
            .retired_string_maps
            .iter()
            .filter(|(generation, _)| map_generations.contains(*generation))
            .collect::<IndexMap<_, _>>();
        let retired_tables = vm
            .data
            .retired_data_tables
            .iter()
            .filter(|(generation, _)| table_generations.contains(*generation))
            .collect::<IndexMap<_, _>>();
        let budget = super::super::SnapshotBudgetView {
            call_stack: &vm.call_stack,
            pending_expressions: &vm.pending_expressions,
            data_table_row_captures: &vm.data_table_row_captures,
            indexed_variables: indexed.len(),
            sparse_defaults: sparse_defaults.len(),
            reference_bindings: references.len(),
            reference_storage_bindings: reference_storage_bindings.len(),
            reference_storages: vm
                .data
                .reference_storages
                .values()
                .map(|storage| &storage.frame)
                .collect(),
            data_tables: &vm.data.data_tables,
            retired_data_tables: retired_tables.values().copied().collect(),
            validate_tables: false,
            string_maps: &vm.data.string_maps,
            retired_string_maps: retired_maps.values().copied().collect(),
            xml_documents: &vm.data.xml_documents,
            xml_document_ids: vm.data.xml_document_ids.len(),
            xml_retired_documents: &vm.data.xml_retired_documents,
            xml_arenas: &vm.data.xml_arenas,
            translation_memory: &vm.data.translation_memory,
            hotkey_state: vm.hotkey_state.as_deref(),
            output_valid,
        };
        super::super::validate_shared_snapshot_budgets(&budget)
            .map_err(serde::ser::Error::custom)?;
        fields!(serializer,
            [!vm.data_table_row_captures.is_empty() => "dataTableRowCaptures": vm.data_table_row_captures,
             vm.next_data_table_row_capture != 0 => "nextDataTableRowCapture": vm.next_data_table_row_capture],
            "version": version,
            "programId": vm.snapshot_program_id,
            "continuationCompatibility": compatibility,
            "hostInitialValues": HostInitialValues(&vm.host_initial_values),
            "pc": vm.pc,
            "currentFunction": vm.current_function,
            "variables": Sequence(vm.data.variables[..variable_count].iter().enumerate().map(|(id, value)| {
                if reset_global(id as VariableId) {
                    Cow::Owned(default_value(&vm.program.variable_layouts[id]))
                } else {
                    Cow::Borrowed(value)
                }
            })),
            "denseVariables": Sequence(vm.data.dense_variables[..variable_count].iter().enumerate().map(|(id, values)| {
                if compacted.contains(&(id as VariableId)) { None } else { values.as_ref() }
            })),
            "indexedVariables": indexed,
            "sparseDefaults": sparse_defaults,
            "referenceBindings": references,
            "referenceStorageBindings": reference_storage_bindings,
            "referenceStorages": reference_storages,
            "callStack": Sequence(vm.call_stack.iter().map(|frame| FrameView { frame, compacted: &compacted })),
            "rng": vm.data.rng,
            "output": vm.output,
            "pendingEvent": pending_event,
            "pendingExpressions": vm.pending_expressions,
            "runtimeStrings": DynamicStrings(vm, omit_dynamic_strings),
            "runtimeStringBase": RuntimeStringBase { len: vm.metadata.runtime_string_base.len, digest: vm.metadata.runtime_string_base.digest },
            "waiting": waiting,
            "inputGeneration": input_generation,
            "systemInput": vm.system_input,
            "hostWait": host_wait,
            "pendingSpriteGeneration": vm.pending_sprite_generation,
            "hostGeneration": host_generation,
            "saveGame": vm.save_game,
            "defaultTitle": vm.default_title,
            "systemPhase": vm.system_phase,
            "shopTask": vm.shop_task,
            "ablupTask": vm.ablup_task,
            "trainControl": vm.train_control,
            "trainTask": vm.train_task,
            "halted": vm.halted,
            "result": vm.result,
            "functionResult": vm.function_result,
            "skipDisplay": vm.skip_display,
            "messageSkip": vm.message_skip,
            "macroMessageSkip": vm.macro_message_skip,
            "macroMessageSkipStopPending": vm.macro_message_skip_stop_pending,
            "animationIntervalMs": vm.animation_interval_ms,
            "noSkipDepth": vm.no_skip_depth,
            "alignment": vm.alignment,
            "kanaMode": vm.kana_mode,
            "fontName": vm.font_name,
            "fontExplicit": vm.font_explicit,
            "fontStyle": vm.font_style,
            "foregroundColor": vm.foreground_color,
            "backgroundColor": vm.background_color,
            "tooltip": vm.tooltip,
            "flowInput": vm.flow_input,
            "hotkeyState": vm.hotkey_state,
            "lineCount": vm.line_count,
            "isTimeout": vm.is_timeout,
            "characterCount": vm.data.character_count,
            "stringMaps": vm.data.string_maps,
            "stringMapGenerations": vm.data.string_map_generations,
            "stringMapNextGeneration": vm.data.string_map_next_generation,
            "retiredStringMaps": retired_maps,
            "xmlDocuments": vm.data.xml_documents,
            "xmlDocumentIds": vm.data.xml_document_ids,
            "xmlDocumentNextId": vm.data.xml_document_next_id,
            "xmlRetiredDocuments": vm.data.xml_retired_documents,
            "xmlArenas": vm.data.xml_arenas,
            "dataTables": vm.data.data_tables,
            "dataTableGenerations": vm.data.data_table_generations,
            "dataTableNextGeneration": vm.data.data_table_next_generation,
            "retiredDataTables": retired_tables,
            "translationMemory": vm.data.translation_memory,
            "approximations": vm.approximations,
            "executedFunctions": vm.executed_functions,
            "executedBuiltins": vm.executed_builtins,
            "startupOutputPending": vm.startup_output_pending,
            "startupPhase": vm.startup_phase,
            "startupReportLineCount": vm.startup_report_line_count,
            "pendingBegin": vm.pending_begin,
        )
    }
}

struct HostInitialValues<'a>(&'a HashMap<VariableId, InitialValue>);

impl Serialize for HostInitialValues<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut values = self.0.iter().collect::<Vec<_>>();
        values.sort_unstable_by_key(|(variable, _)| **variable);
        let mut sequence = serializer.serialize_seq(Some(values.len()))?;
        for (variable, value) in values {
            sequence.serialize_element(&HostInitialValue {
                variable: *variable,
                value: value.clone(),
            })?;
        }
        sequence.end()
    }
}

struct DynamicStrings<'a>(&'a Vm, bool);

impl Serialize for DynamicStrings<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let base = self.0.program.strings.len();
        if self.1 {
            return serializer.serialize_seq(Some(0))?.end();
        }
        let mut seq = serializer.serialize_seq(Some(self.0.dynamic_strings.len() - base))?;
        for value in self.0.dynamic_strings.iter_values().skip(base) {
            seq.serialize_element(value)?;
        }
        seq.end()
    }
}

struct FrameView<'a> {
    frame: &'a CallFrame,
    compacted: &'a HashSet<VariableId>,
}

impl Serialize for FrameView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let frame = self.frame;
        let mut state = serializer.serialize_struct(
            "CallFrame",
            9 + usize::from(!frame.temporary_state.is_empty()),
        )?;
        state.serialize_field("returnPc", &frame.return_pc)?;
        state.serialize_field("function", &frame.function)?;
        state.serialize_field(
            "frameState",
            &Sequence(frame.frame_state.iter().map(|state| FrameStateView {
                state,
                compact: self.compacted.contains(&state.variable),
            })),
        )?;
        if !frame.temporary_state.is_empty() {
            state.serialize_field(
                "temporaryState",
                &Sequence(frame.temporary_state.iter().map(|state| FrameStateView {
                    state,
                    compact: false,
                })),
            )?;
        }
        state.serialize_field("tailReferenceSources", &frame.tail_reference_sources)?;
        state.serialize_field("eventDispatch", &frame.event_dispatch)?;
        state.serialize_field("eventSingle", &frame.event_single)?;
        state.serialize_field("dispatchRemaining", &frame.dispatch_remaining)?;
        state.serialize_field("dispatchTerminal", &frame.dispatch_terminal)?;
        state.serialize_field("expressionReturnType", &frame.expression_return_type)?;
        state.end()
    }
}

struct FrameStateView<'a> {
    state: &'a FrameVariableState,
    compact: bool,
}

struct ReferenceStorageView<'a> {
    id: u64,
    state: &'a FrameVariableState,
    compact: bool,
}

impl Serialize for ReferenceStorageView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        fields!(serializer,
            "id": self.id,
            "state": FrameStateView { state: self.state, compact: self.compact },
        )
    }
}

impl Serialize for FrameStateView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = self.state;
        let mut sparse = value.sparse.iter().collect::<Vec<_>>();
        sparse.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        fields!(serializer,
            "variable": value.variable,
            "scalar": value.scalar,
            "dense": if self.compact { None } else { value.dense.as_ref() },
            "denseDirty": if self.compact { None } else { value.dense_dirty.as_ref() },
            "denseDirtyIndices": if self.compact { None } else { value.dense_dirty_indices.as_ref() },
            "sparse": sparse,
            "sparseDefaults": value.sparse_defaults,
            "reference": value.reference,
            "referenceStorage": value.reference_storage,
            "storage": value.storage,
        )
    }
}

pub(super) fn compacted_variables<'a>(
    dense_variables: &[Option<Vec<Value>>],
    call_stack: &'a [CallFrame],
    reference_storages: impl Iterator<Item = &'a FrameVariableState> + Clone,
    indexed_variables: impl Iterator<Item = VariableId>,
    program: &Program,
) -> HashSet<VariableId> {
    let count = dense_variables
        .iter()
        .flatten()
        .map(Vec::len)
        .chain(
            call_stack
                .iter()
                .flat_map(|frame| &frame.frame_state)
                .filter_map(|state| state.dense.as_ref())
                .map(Vec::len),
        )
        .chain(
            reference_storages
                .clone()
                .filter_map(|state| state.dense.as_ref())
                .map(Vec::len),
        )
        .fold(0_usize, usize::saturating_add);
    if count <= super::super::MAX_SNAPSHOT_DENSE_VALUES {
        return HashSet::new();
    }
    let mut frame_defaults = HashMap::new();
    for state in call_stack
        .iter()
        .flat_map(|frame| &frame.frame_state)
        .chain(reference_storages)
    {
        let Some(layout) = program.variable_layouts.get(state.variable as usize) else {
            continue;
        };
        let default = default_value(layout);
        let all_default = state.scalar == default
            && state.sparse.is_empty()
            && state.sparse_defaults.is_empty()
            && state
                .dense
                .as_ref()
                .is_none_or(|values| values.iter().all(|v| *v == default));
        frame_defaults
            .entry(state.variable)
            .and_modify(|value| *value &= all_default)
            .or_insert(all_default);
    }
    let indexed = indexed_variables.collect::<HashSet<_>>();
    dense_variables
        .iter()
        .enumerate()
        .filter_map(|(id, values)| {
            let layout = program.variable_layouts.get(id)?;
            let id = id as VariableId;
            ((values.is_some() || frame_defaults.contains_key(&id))
                && layout.default_int == 0
                && (!layout.character || values.is_none())
                && !indexed.contains(&id)
                && frame_defaults.get(&id).copied().unwrap_or(true)
                && values
                    .as_ref()
                    .is_none_or(|values| values.iter().all(|v| *v == default_value(layout))))
            .then_some(id)
        })
        .collect()
}
