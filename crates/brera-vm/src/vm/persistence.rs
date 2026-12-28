use super::shop::ShopStage;
use super::train::TrainStage;
use super::*;
use super::{compatibility::VM_CONTINUATION_ABI, host_contract};
use crate::valid_save_array;
use brera_core::{EraString, ProgramLayout, ProgramLayoutIssue};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

#[path = "load_document.rs"]
mod load_document;
#[path = "save_document.rs"]
mod save_document;
#[path = "save_game.rs"]
mod save_game;
#[path = "snapshot.rs"]
mod snapshot;

#[derive(Debug, Error, Eq, PartialEq)]
pub enum SnapshotError {
    #[error("unsupported Brera snapshot version {0:#010x}")]
    Version(u32),
    #[error("snapshot continuation metadata format {0} is unsupported (supported: 1)")]
    ContinuationFormat(u32),
    #[error("snapshot continuation ABI {0} is unsupported (supported: {VM_CONTINUATION_ABI})")]
    ContinuationAbi(u32),
    #[error("snapshot belongs to a different compiled program")]
    Program,
    #[error("snapshot state is malformed: {0}")]
    Malformed(&'static str),
    #[error(
        "snapshot state is malformed: dense variable {variable} expects {expected} values, got {actual}"
    )]
    DenseVariableLayout {
        variable: String,
        expected: usize,
        actual: usize,
    },
    #[error(
        "snapshot state is malformed: scalar variable {variable} expects {expected}, got {actual}"
    )]
    ScalarVariableLayout {
        variable: String,
        expected: &'static str,
        actual: &'static str,
    },
}

pub(super) const MAX_SNAPSHOT_CALL_STACK: usize = 65_536;
const MAX_SNAPSHOT_FRAME_VARIABLES: usize = 1_000_000;
const MAX_SNAPSHOT_DISPATCH_ITEMS: usize = 1_000_000;
pub(super) const MAX_SNAPSHOT_PENDING_EXPRESSIONS: usize = 65_536;
const MAX_SNAPSHOT_INDEXED_VARIABLES: usize = 1_000_000;
pub(super) const MAX_SNAPSHOT_TABLES: usize = 4_096;
pub(super) const MAX_SNAPSHOT_TABLE_ROWS: usize = 1_000_000;
pub(super) const MAX_SNAPSHOT_TABLE_CELLS: usize = 10_000_000;
pub(super) const MAX_SNAPSHOT_TABLE_BYTES: usize = crate::data_table::MAX_DATA_TABLE_BYTES;
pub(super) const MAX_SNAPSHOT_STRING_MAPS: usize = 4_096;
pub(super) const MAX_SNAPSHOT_MAP_ENTRIES: usize = 1_000_000;
pub(super) const MAX_SNAPSHOT_MAP_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_SNAPSHOT_XML_DOCUMENTS: usize = 4_096;
pub(super) const MAX_SNAPSHOT_XML_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_SNAPSHOT_XML_RETIRED_DOCUMENTS: usize = 256;
pub(super) const MAX_SNAPSHOT_XML_RETIRED_BYTES: usize = 128 * 1024 * 1024;
const MAX_SNAPSHOT_OUTPUT_OPS: usize = 1_000_000;
const MAX_SNAPSHOT_BUTTON_VALUES: usize = 1_000_000;
pub(super) const MAX_SNAPSHOT_OUTPUT_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_SNAPSHOT_DENSE_VALUES: usize = 2_000_000;
const MAX_SNAPSHOT_DENSE_TEXT_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_SNAPSHOT_RUNTIME_STRING_BYTES: usize = 64 * 1024 * 1024;

fn next_generation(generation: u64) -> u64 {
    generation.wrapping_add(1).max(1)
}

fn xml_selection_sink(mut sink: &ExpressionSink) -> &ExpressionSink {
    while let ExpressionSink::BuiltinGraphicsGuard { sink: inner, .. } = sink {
        sink = inner;
    }
    sink
}

pub(super) fn normalize_xml_identity_snapshot(
    snapshot: &mut VmSnapshot,
) -> Result<(), SnapshotError> {
    let mut used = HashSet::new();
    for (name, id) in &snapshot.xml_document_ids {
        if *id == 0 || !snapshot.xml_documents.contains_key(name) || !used.insert(*id) {
            return Err(SnapshotError::Malformed("XML document identity"));
        }
    }
    for (id, (_, xml)) in &snapshot.xml_retired_documents {
        if *id == 0 || !used.insert(*id) || validate_document_allow_empty(xml).is_err() {
            return Err(SnapshotError::Malformed("retired XML document"));
        }
    }
    for id in snapshot.xml_arenas.keys() {
        if *id == 0 || !used.contains(id) {
            return Err(SnapshotError::Malformed("XML document arena identity"));
        }
    }
    for (name, id) in &snapshot.xml_document_ids {
        if let Some(arena) = snapshot.xml_arenas.get(id) {
            let serialized = arena
                .serialize()
                .map_err(|_| SnapshotError::Malformed("XML arena"))?;
            if snapshot.xml_documents.get(name) != Some(&serialized) {
                return Err(SnapshotError::Malformed("XML arena cache"));
            }
        }
    }
    for (id, (_, xml)) in &snapshot.xml_retired_documents {
        if let Some(arena) = snapshot.xml_arenas.get(id) {
            let serialized = arena
                .serialize()
                .map_err(|_| SnapshotError::Malformed("XML arena"))?;
            if &serialized != xml {
                return Err(SnapshotError::Malformed("XML arena cache"));
            }
        }
    }
    for identity in snapshot
        .pending_expressions
        .iter()
        .flat_map(|pending| &pending.machine().frames)
        .filter_map(|frame| frame.sink.xml_source_identity())
    {
        if snapshot.xml_document_ids.get(&identity.name) != Some(&identity.id)
            && !snapshot
                .xml_retired_documents
                .get(&identity.id)
                .is_some_and(|(name, _)| name == &identity.name)
        {
            return Err(SnapshotError::Malformed("XML expression source identity"));
        }
    }
    let missing_selection = snapshot
        .pending_expressions
        .iter()
        .flat_map(|pending| pending.machine().frames.iter())
        .any(|frame| match xml_selection_sink(&frame.sink) {
            ExpressionSink::XmlRemovePath { .. } => false,
            ExpressionSink::XmlRemoveAll { request, .. } => request.selection.is_none(),
            ExpressionSink::XmlAdd { state, stage, .. } => *stage > 1 && state.selection.is_none(),
            ExpressionSink::XmlAddOrdered { state, stage, .. } => {
                *stage > 2 && state.selection.is_none()
            }
            ExpressionSink::XmlReplace { state, stage, .. } => {
                *stage > 1 && state.selection.is_none()
            }
            ExpressionSink::XmlReplaceOrdered { state, stage, .. } => {
                *stage > 2 && state.selection.is_none()
            }
            _ => false,
        });
    if missing_selection {
        return Err(SnapshotError::Malformed("XML mutation selection"));
    }
    for frame in snapshot
        .pending_expressions
        .iter()
        .flat_map(|pending| &pending.machine().frames)
    {
        let (identity, selection) = match xml_selection_sink(&frame.sink) {
            ExpressionSink::XmlRemovePath { request, .. }
            | ExpressionSink::XmlRemoveAll { request, .. } => {
                (request.source_identity.as_ref(), request.selection.as_ref())
            }
            ExpressionSink::XmlSetPath { request, .. }
            | ExpressionSink::XmlSetValue { request, .. }
            | ExpressionSink::XmlSetAllBeforeValue { request, .. }
            | ExpressionSink::XmlSetStyleBeforeValue { request, .. }
            | ExpressionSink::XmlSetFinish { request, .. } => {
                (request.source_identity.as_ref(), request.selection.as_ref())
            }
            ExpressionSink::XmlGetOutput {
                source_identity,
                selection,
                ..
            }
            | ExpressionSink::XmlGetStyleBeforeOutput {
                source_identity,
                selection,
                ..
            }
            | ExpressionSink::XmlGetOutputAfterStyle {
                source_identity,
                selection,
                ..
            }
            | ExpressionSink::XmlGetStyle {
                source_identity,
                selection,
                ..
            } => (source_identity.as_ref(), selection.as_ref()),
            ExpressionSink::XmlAdd { request, state, .. }
            | ExpressionSink::XmlAddOrdered { request, state, .. } => {
                (request.source_identity.as_ref(), state.selection.as_ref())
            }
            ExpressionSink::XmlReplace { request, state, .. }
            | ExpressionSink::XmlReplaceOrdered { request, state, .. } => {
                (request.source_identity.as_ref(), state.selection.as_ref())
            }
            _ => continue,
        };
        let Some(selection) = selection else {
            continue;
        };
        let arena = match (identity, selection.local_arena.as_ref()) {
            (Some(identity), None) => snapshot.xml_arenas.get(&identity.id),
            (None, Some(arena)) => Some(arena),
            _ => None,
        }
        .ok_or(SnapshotError::Malformed("XML selection document"))?;
        arena
            .validate_integrity()
            .map_err(|_| SnapshotError::Malformed("XML arena"))?;
        if selection.guard_revision.is_some_and(|revision| {
            identity.is_none()
                || selection.local_arena.is_some()
                || !selection.nodes.is_empty()
                || !selection.suffix.is_empty()
                || revision > arena.revision()
        }) {
            return Err(SnapshotError::Malformed("XML selection guard"));
        }
        let mut nodes = HashSet::new();
        if selection.nodes.iter().any(|node| {
            (!nodes.insert(*node) && !arena.is_namespace_target(*node))
                || !arena.contains_node(*node)
        }) {
            return Err(SnapshotError::Malformed("XML selection nodes"));
        }
    }
    let mut next = snapshot.xml_document_next_id.max(1);
    if let Some(maximum) = used.iter().copied().max()
        && next <= maximum
    {
        next = next_generation(maximum);
    }
    while used.contains(&next) {
        next = next_generation(next);
    }
    snapshot.xml_document_next_id = next;
    Ok(())
}

pub(super) fn pending_xml_arena_bytes(
    pending_expressions: &[PendingExpression],
) -> Result<usize, SnapshotError> {
    pending_xml_arena_bytes_inner(pending_expressions, true)
}

pub(super) fn live_pending_xml_arena_bytes(
    pending_expressions: &[PendingExpression],
) -> Result<usize, SnapshotError> {
    pending_xml_arena_bytes_inner(pending_expressions, false)
}

fn pending_xml_arena_bytes_inner(
    pending_expressions: &[PendingExpression],
    validate: bool,
) -> Result<usize, SnapshotError> {
    pending_expressions
        .iter()
        .flat_map(|pending| pending.machine().frames.iter())
        .try_fold(0_usize, |total, frame| {
            total
                .checked_add(xml_sink_retained_bytes(&frame.sink, validate)?)
                .ok_or(SnapshotError::Malformed("snapshot budget"))
        })
}

pub(super) fn xml_sink_retained_bytes(
    sink: &ExpressionSink,
    validate: bool,
) -> Result<usize, SnapshotError> {
    let selection = match sink {
        ExpressionSink::XmlRemovePath { request, .. }
        | ExpressionSink::XmlRemoveAll { request, .. } => request.selection.as_ref(),
        ExpressionSink::XmlSetPath { request, .. }
        | ExpressionSink::XmlSetValue { request, .. }
        | ExpressionSink::XmlSetAllBeforeValue { request, .. }
        | ExpressionSink::XmlSetStyleBeforeValue { request, .. }
        | ExpressionSink::XmlSetFinish { request, .. } => request.selection.as_ref(),
        ExpressionSink::XmlGetOutput { selection, .. }
        | ExpressionSink::XmlGetStyleBeforeOutput { selection, .. }
        | ExpressionSink::XmlGetOutputAfterStyle { selection, .. }
        | ExpressionSink::XmlGetStyle { selection, .. } => selection.as_ref(),
        ExpressionSink::XmlAdd { state, .. } | ExpressionSink::XmlAddOrdered { state, .. } => {
            state.selection.as_ref()
        }
        ExpressionSink::XmlReplace { state, .. }
        | ExpressionSink::XmlReplaceOrdered { state, .. } => state.selection.as_ref(),
        ExpressionSink::XmlWriteback { updated, .. } => return Ok(updated.len()),
        ExpressionSink::BuiltinGraphicsGuard { sink, .. } => {
            return xml_sink_retained_bytes(sink, validate);
        }
        _ => None,
    };
    let Some(selection) = selection else {
        return Ok(0);
    };
    if validate && let Some(arena) = selection.local_arena.as_ref() {
        arena
            .validate_integrity()
            .map_err(|_| SnapshotError::Malformed("XML arena"))?;
    }
    selection
        .retained_bytes()
        .ok_or(SnapshotError::Malformed("snapshot budget"))
}

fn rebase_snapshot_generations(
    snapshot: &mut VmSnapshot,
    input_generation: u64,
    host_generation: u64,
) {
    if snapshot.input_generation <= input_generation {
        let generation = next_generation(input_generation);
        snapshot.input_generation = generation;
        if let Some(wait) = &mut snapshot.waiting {
            wait.generation = generation;
        }
    }
    if snapshot.host_generation <= host_generation {
        let generation = next_generation(host_generation);
        snapshot.host_generation = generation;
        if let Some(wait) = &mut snapshot.host_wait {
            wait.id = generation;
            if matches!(snapshot.pending_event, Some(VmEvent::HostRequest { .. })) {
                snapshot.pending_event = Some(wait.event());
            }
        }
    }
}

fn validate_snapshot_restore_integrity(snapshot: &VmSnapshot) -> Result<(), SnapshotError> {
    if snapshot.character_count as usize > crate::MAX_CHARACTERS
        || snapshot
            .waiting
            .as_ref()
            .is_some_and(|wait| wait.validate().is_err())
    {
        return Err(SnapshotError::Malformed("character or input state"));
    }
    if snapshot
        .waiting
        .as_ref()
        .is_some_and(|wait| wait.generation != snapshot.input_generation)
        || snapshot
            .host_wait
            .as_ref()
            .is_some_and(|wait| wait.id != snapshot.host_generation)
    {
        return Err(SnapshotError::Malformed("call or input state"));
    }
    if let Some(event) = &snapshot.pending_event {
        let valid = match event {
            VmEvent::Fault { .. } => true,
            VmEvent::HostRequest { .. } => snapshot
                .host_wait
                .as_ref()
                .is_some_and(|wait| wait.event() == *event),
            VmEvent::Quit { .. } => {
                snapshot.halted
                    && snapshot.waiting.is_none()
                    && snapshot.host_wait.is_none()
                    && snapshot.pending_expressions.is_empty()
            }
            _ => false,
        };
        if !valid {
            return Err(SnapshotError::Malformed("pending event"));
        }
    }
    if snapshot.host_wait.as_ref().is_some_and(|wait| {
        !host_contract::is_valid(&wait.request, &wait.continuation)
            || !host_contract::is_restore_safe(&wait.request)
    }) {
        return Err(SnapshotError::Malformed("host request"));
    }
    Ok(())
}

fn validate_train_task(snapshot: &VmSnapshot, program: &Program) -> Result<(), SnapshotError> {
    let Some(task) = snapshot.train_task.as_ref() else {
        return Ok(());
    };
    let length = program
        .variables
        .iter()
        .rposition(|name| name == "TRAINNAME")
        .and_then(|variable| program.variable_layouts.get(variable))
        .and_then(|layout| layout.dimensions.first())
        .map_or(0, |length| i64::from(*length));
    let counters_valid = (0..=length).contains(&task.scan_index)
        && (0..=length).contains(&task.scan_choice)
        && task.scan_choice <= task.scan_index
        && (0..=length).contains(&task.printed)
        && (task.stage != TrainStage::WaitComAble || task.scan_choice > 0);
    if !counters_valid {
        return Err(SnapshotError::Malformed("train task state"));
    }
    Ok(())
}

fn function_contains_pc(program: &Program, function: u32, pc: u32) -> bool {
    program
        .function(function)
        .is_some_and(|function| (function.entry..function.end).contains(&pc))
}

fn function_ends_at_pc(program: &Program, function: u32, pc: u32) -> bool {
    program
        .function(function)
        .is_some_and(|function| function.end == pc)
}

fn function_contains_return_pc(program: &Program, function: u32, pc: u32) -> bool {
    program
        .function(function)
        .is_some_and(|function| (function.entry..=function.end).contains(&pc))
}

pub(super) fn pending_frame_initializer_continuations(
    pending_expressions: &[PendingExpression],
) -> impl Iterator<Item = (&FrameInitializationCall, &[VariableId])> {
    pending_expressions.iter().filter_map(|pending| {
        let PendingExpression::Values { continuation, .. } = pending else {
            return None;
        };
        let ExpressionContinuation::FrameInitializer {
            call, variables, ..
        } = continuation.as_ref()
        else {
            return None;
        };
        Some((call, variables.as_slice()))
    })
}

pub(super) fn pending_temporary_state(call: &FrameInitializationCall) -> &[FrameVariableState] {
    match call {
        FrameInitializationCall::Statement {
            temporary_state, ..
        }
        | FrameInitializationCall::Expression {
            temporary_state, ..
        }
        | FrameInitializationCall::Dispatch {
            temporary_state, ..
        } => temporary_state,
        FrameInitializationCall::Startup { .. } => &[],
    }
}

pub(super) struct SnapshotBudgetView<'a> {
    pub call_stack: &'a [CallFrame],
    pub pending_expressions: &'a [PendingExpression],
    pub data_table_row_captures: &'a BTreeMap<u64, DataTableRowCapture>,
    pub indexed_variables: usize,
    pub sparse_defaults: usize,
    pub reference_bindings: usize,
    pub reference_storage_bindings: usize,
    pub reference_storages: Vec<&'a FrameVariableState>,
    pub data_tables: &'a DataTables,
    pub retired_data_tables: Vec<&'a DataTable>,
    pub validate_tables: bool,
    pub string_maps: &'a StringMaps,
    pub retired_string_maps: Vec<&'a StringMap>,
    pub xml_documents: &'a XmlDocuments,
    pub xml_document_ids: usize,
    pub xml_retired_documents: &'a XmlRetiredDocuments,
    pub xml_arenas: &'a BTreeMap<u64, XmlArena>,
    pub translation_memory: &'a TranslationMemoryState,
    pub hotkey_state: Option<&'a [i64]>,
    pub output_valid: bool,
}

pub(super) fn validate_shared_snapshot_budgets(
    view: &SnapshotBudgetView<'_>,
) -> Result<(), SnapshotError> {
    if view.call_stack.len() > MAX_SNAPSHOT_CALL_STACK
        || view.pending_expressions.len() > MAX_SNAPSHOT_PENDING_EXPRESSIONS
        || view.data_table_row_captures.len() > MAX_SNAPSHOT_PENDING_EXPRESSIONS
        || view.indexed_variables > MAX_SNAPSHOT_INDEXED_VARIABLES
        || view.sparse_defaults > MAX_SNAPSHOT_INDEXED_VARIABLES
        || view.data_tables.len() + view.retired_data_tables.len() > MAX_SNAPSHOT_TABLES
        || view.string_maps.len() + view.retired_string_maps.len() > MAX_SNAPSHOT_STRING_MAPS
        || view.xml_documents.len() > MAX_SNAPSHOT_XML_DOCUMENTS
        || view.xml_document_ids > view.xml_documents.len()
        || view.xml_retired_documents.len() > MAX_SNAPSHOT_XML_RETIRED_DOCUMENTS
        || view.xml_arenas.len() > MAX_SNAPSHOT_XML_DOCUMENTS + MAX_SNAPSHOT_XML_RETIRED_DOCUMENTS
        || view.reference_storages.len() > MAX_REFERENCE_STORAGES
        || view.reference_storage_bindings > view.reference_bindings
        || !view.translation_memory.is_valid()
        || view
            .hotkey_state
            .is_some_and(|values| values.len() > MAX_HOTKEY_STATE_VALUES)
        || !view.output_valid
    {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    let frame_variables = view
        .call_stack
        .iter()
        .try_fold(0_usize, |count, frame| {
            count
                .checked_add(frame.frame_state.len())?
                .checked_add(frame.temporary_state.len())?
                .checked_add(frame.tail_reference_sources.len())
        })
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let continuation_frame_variables =
        pending_frame_initializer_continuations(view.pending_expressions)
            .try_fold(0_usize, |count, (call, variables)| {
                let (frame_state, values, references) = match call {
                    FrameInitializationCall::Statement {
                        frame_state,
                        values,
                        reference_sources,
                        tail_reference_sources,
                        ..
                    } => (
                        frame_state.len(),
                        values.len(),
                        reference_sources
                            .len()
                            .checked_add(tail_reference_sources.len())?,
                    ),
                    FrameInitializationCall::Expression {
                        frame_state,
                        values,
                        reference_sources,
                        ..
                    } => (frame_state.len(), values.len(), reference_sources.len()),
                    FrameInitializationCall::Dispatch {
                        frame_state,
                        dispatch_remaining,
                        ..
                    } => (frame_state.len(), 0, dispatch_remaining.len()),
                    FrameInitializationCall::Startup { .. } => (0, 0, 0),
                };
                count
                    .checked_add(frame_state)?
                    .checked_add(pending_temporary_state(call).len())?
                    .checked_add(values)?
                    .checked_add(references)?
                    .checked_add(variables.len())
            })
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let frame_variables = frame_variables
        .checked_add(continuation_frame_variables)
        .and_then(|count| count.checked_add(view.reference_storages.len()))
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let temporary_text_bytes = view
        .call_stack
        .iter()
        .flat_map(|frame| &frame.temporary_state)
        .chain(
            pending_frame_initializer_continuations(view.pending_expressions)
                .flat_map(|(call, _)| pending_temporary_state(call)),
        )
        .try_fold(0_usize, |bytes, state| {
            if state.dense.is_some()
                || state.dense_dirty.is_some()
                || state.dense_dirty_indices.is_some()
                || !state.sparse.is_empty()
                || !state.sparse_defaults.is_empty()
                || state.reference.is_some()
                || state.reference_storage.is_some()
                || state.storage.is_some()
            {
                return None;
            }
            let text = match &state.scalar {
                Value::Text(value) => era_string_storage_bytes(value)?,
                Value::Int(_) | Value::Empty => 0,
            };
            bytes.checked_add(text)
        })
        .ok_or(SnapshotError::Malformed("temporary frame state"))?;
    if temporary_text_bytes > MAX_SNAPSHOT_DENSE_TEXT_BYTES {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    let frame_sparse_defaults = view
        .call_stack
        .iter()
        .flat_map(|frame| &frame.frame_state)
        .try_fold(0_usize, |count, state| {
            count
                .checked_add(state.sparse_defaults.len())
                .ok_or(SnapshotError::Malformed("snapshot budget"))
        })?
        .checked_add(
            pending_frame_initializer_continuations(view.pending_expressions)
                .map(|(call, _)| call)
                .try_fold(0_usize, |count, call| {
                    let states = match call {
                        FrameInitializationCall::Statement { frame_state, .. }
                        | FrameInitializationCall::Expression { frame_state, .. }
                        | FrameInitializationCall::Dispatch { frame_state, .. } => {
                            frame_state.as_slice()
                        }
                        FrameInitializationCall::Startup { .. } => &[],
                    };
                    let state_count = states.iter().try_fold(0_usize, |count, state| {
                        count.checked_add(state.sparse_defaults.len())
                    })?;
                    count.checked_add(state_count)
                })
                .ok_or(SnapshotError::Malformed("snapshot budget"))?,
        )
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let storage_sparse_entries =
        view.reference_storages
            .iter()
            .copied()
            .try_fold(0_usize, |count, storage| {
                count
                    .checked_add(storage.sparse_defaults.len())
                    .and_then(|count| count.checked_add(storage.sparse.len()))
                    .ok_or(SnapshotError::Malformed("snapshot budget"))
            })?;
    let dispatch_items = view
        .call_stack
        .iter()
        .try_fold(0_usize, |count, frame| {
            count.checked_add(frame.dispatch_remaining.len())
        })
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    if frame_variables > MAX_SNAPSHOT_FRAME_VARIABLES
        || frame_sparse_defaults
            .checked_add(storage_sparse_entries)
            .is_none_or(|count| count > MAX_SNAPSHOT_INDEXED_VARIABLES)
        || dispatch_items > MAX_SNAPSHOT_DISPATCH_ITEMS
    {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    let mut rows = 0_usize;
    let mut cells = 0_usize;
    let mut table_bytes = 0_usize;
    for (name, table) in view.data_tables {
        let bytes = if view.validate_tables {
            table.allocation_bytes()
        } else {
            table.validate_snapshot_budget().ok()
        }
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        table_bytes = table_bytes
            .checked_add(name.utf16_len().saturating_mul(2))
            .and_then(|count| count.checked_add(bytes))
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        rows = rows
            .checked_add(table.rows.len())
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        cells = cells
            .checked_add(
                table
                    .rows
                    .len()
                    .checked_mul(table.columns.len())
                    .ok_or(SnapshotError::Malformed("snapshot budget"))?,
            )
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        if rows > MAX_SNAPSHOT_TABLE_ROWS
            || cells > MAX_SNAPSHOT_TABLE_CELLS
            || table_bytes > MAX_SNAPSHOT_TABLE_BYTES
        {
            return Err(SnapshotError::Malformed("snapshot budget"));
        }
        if view.validate_tables {
            table
                .validate_snapshot()
                .map_err(SnapshotError::Malformed)?;
        }
    }
    for table in view.retired_data_tables.iter().copied() {
        let bytes = if view.validate_tables {
            table.allocation_bytes()
        } else {
            table.validate_snapshot_budget().ok()
        }
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        table_bytes = table_bytes
            .checked_add(bytes)
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        rows = rows
            .checked_add(table.rows.len())
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        cells = cells
            .checked_add(
                table
                    .rows
                    .len()
                    .checked_mul(table.columns.len())
                    .ok_or(SnapshotError::Malformed("snapshot budget"))?,
            )
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        if view.validate_tables {
            table
                .validate_snapshot()
                .map_err(SnapshotError::Malformed)?;
        }
    }
    let (captured_rows, captured_cells, captured_bytes) =
        data_table_capture_budget(view.data_table_row_captures)
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    rows = rows
        .checked_add(captured_rows)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    cells = cells
        .checked_add(captured_cells)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    table_bytes = table_bytes
        .checked_add(captured_bytes)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    if rows > MAX_SNAPSHOT_TABLE_ROWS
        || cells > MAX_SNAPSHOT_TABLE_CELLS
        || table_bytes > MAX_SNAPSHOT_TABLE_BYTES
    {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    let map_entries = string_maps_snapshot_entries(view.string_maps)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?
        .checked_add(
            view.retired_string_maps
                .iter()
                .copied()
                .try_fold(0_usize, |total, map| total.checked_add(map.len()))
                .ok_or(SnapshotError::Malformed("snapshot budget"))?,
        )
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let map_bytes = string_maps_snapshot_bytes(view.string_maps)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?
        .checked_add(
            view.retired_string_maps
                .iter()
                .copied()
                .try_fold(0_usize, |total, map| {
                    map.iter().try_fold(total, |total, (key, value)| {
                        total
                            .checked_add(key.utf16_len().checked_mul(2)?)?
                            .checked_add(value.utf16_len().checked_mul(2)?)
                    })
                })
                .ok_or(SnapshotError::Malformed("snapshot budget"))?,
        )
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let xml_bytes = xml_documents_snapshot_bytes(view.xml_documents)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let retired_xml_bytes = xml_retired_documents_snapshot_bytes(view.xml_retired_documents)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    let arena_bytes = view
        .xml_arenas
        .values()
        .try_fold(0_usize, |total, arena| {
            arena
                .validate_integrity()
                .map_err(|_| SnapshotError::Malformed("XML arena"))?;
            total
                .checked_add(arena.estimated_serialized_bytes())
                .ok_or(SnapshotError::Malformed("snapshot budget"))
        })?
        .checked_add(pending_xml_arena_bytes(view.pending_expressions)?)
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    if map_entries > MAX_SNAPSHOT_MAP_ENTRIES
        || map_bytes > MAX_SNAPSHOT_MAP_BYTES
        || xml_bytes > MAX_SNAPSHOT_XML_BYTES
        || retired_xml_bytes > MAX_SNAPSHOT_XML_RETIRED_BYTES
        || arena_bytes > MAX_SNAPSHOT_XML_BYTES.saturating_add(MAX_SNAPSHOT_XML_RETIRED_BYTES)
    {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    Ok(())
}

fn validate_snapshot_budgets(snapshot: &VmSnapshot) -> Result<(), SnapshotError> {
    let view = SnapshotBudgetView {
        call_stack: &snapshot.call_stack,
        pending_expressions: &snapshot.pending_expressions,
        data_table_row_captures: &snapshot.data_table_row_captures,
        indexed_variables: snapshot.indexed_variables.len(),
        sparse_defaults: snapshot.sparse_defaults.len(),
        reference_bindings: snapshot.reference_bindings.len(),
        reference_storage_bindings: snapshot.reference_storage_bindings.len(),
        reference_storages: snapshot
            .reference_storages
            .iter()
            .map(|storage| &storage.state)
            .collect(),
        data_tables: &snapshot.data_tables,
        retired_data_tables: snapshot.retired_data_tables.values().collect(),
        validate_tables: true,
        string_maps: &snapshot.string_maps,
        retired_string_maps: snapshot.retired_string_maps.values().collect(),
        xml_documents: &snapshot.xml_documents,
        xml_document_ids: snapshot.xml_document_ids.len(),
        xml_retired_documents: &snapshot.xml_retired_documents,
        xml_arenas: &snapshot.xml_arenas,
        translation_memory: &snapshot.translation_memory,
        hotkey_state: snapshot.hotkey_state.as_deref(),
        output_valid: snapshot.output.within_snapshot_budget(
            MAX_SNAPSHOT_OUTPUT_OPS,
            MAX_SNAPSHOT_BUTTON_VALUES,
            MAX_SNAPSHOT_OUTPUT_TEXT_BYTES,
        ),
    };
    validate_shared_snapshot_budgets(&view)?;
    validate_dense_snapshot_budget(
        snapshot
            .dense_variables
            .iter()
            .flatten()
            .flatten()
            .chain(
                snapshot
                    .call_stack
                    .iter()
                    .flat_map(|frame| {
                        frame
                            .frame_state
                            .iter()
                            .filter_map(|state| state.dense.as_ref())
                    })
                    .flatten(),
            )
            .chain(
                pending_frame_initializer_continuations(&snapshot.pending_expressions)
                    .map(|(call, _)| call)
                    .flat_map(|call| {
                        let states: &[FrameVariableState] = match call {
                            FrameInitializationCall::Statement { frame_state, .. }
                            | FrameInitializationCall::Expression { frame_state, .. }
                            | FrameInitializationCall::Dispatch { frame_state, .. } => {
                                frame_state.as_slice()
                            }
                            FrameInitializationCall::Startup { .. } => &[],
                        };
                        states
                    })
                    .flat_map(|state| state.dense.as_ref())
                    .flat_map(|values| values.iter()),
            )
            .chain(
                snapshot
                    .reference_storages
                    .iter()
                    .filter_map(|storage| storage.state.dense.as_ref())
                    .flat_map(|values| values.iter()),
            ),
    )?;
    Ok(())
}

pub(super) fn string_maps_snapshot_bytes(maps: &StringMaps) -> Option<usize> {
    maps.iter().try_fold(0_usize, |total, (name, map)| {
        let name_bytes = name.utf16_len().checked_mul(2)?;
        map.iter()
            .try_fold(total.checked_add(name_bytes)?, |total, (key, value)| {
                total
                    .checked_add(key.utf16_len().checked_mul(2)?)?
                    .checked_add(value.utf16_len().checked_mul(2)?)
            })
    })
}

pub(super) fn string_maps_snapshot_entries(maps: &StringMaps) -> Option<usize> {
    maps.values()
        .try_fold(0_usize, |total, map| total.checked_add(map.len()))
}

pub(super) fn string_maps_snapshot_bytes_with_retired(
    maps: &StringMaps,
    retired: &IndexMap<u64, StringMap>,
) -> Option<usize> {
    string_maps_snapshot_bytes(maps)?.checked_add(retired.values().try_fold(
        0_usize,
        |total, map| {
            map.iter().try_fold(total, |total, (key, value)| {
                total
                    .checked_add(key.utf16_len().checked_mul(2)?)?
                    .checked_add(value.utf16_len().checked_mul(2)?)
            })
        },
    )?)
}

pub(super) fn string_maps_snapshot_entries_with_retired(
    maps: &StringMaps,
    retired: &IndexMap<u64, StringMap>,
) -> Option<usize> {
    string_maps_snapshot_entries(maps)?.checked_add(
        retired
            .values()
            .try_fold(0_usize, |total, map| total.checked_add(map.len()))?,
    )
}

pub(super) fn validate_dense_snapshot_budget<'a>(
    mut values: impl Iterator<Item = &'a Value>,
) -> Result<(), SnapshotError> {
    values.try_fold((0_usize, 0_usize), |(values, total_text_bytes), value| {
        let value_text_bytes = match value {
            Value::Text(EraString::Utf8(value)) => value.len(),
            Value::Text(EraString::Utf16(value)) => value
                .len()
                .checked_mul(std::mem::size_of::<u16>())
                .ok_or(SnapshotError::Malformed("snapshot budget"))?,
            Value::Empty | Value::Int(_) => 0,
        };
        let values = values
            .checked_add(1)
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        let total_text_bytes = total_text_bytes
            .checked_add(value_text_bytes)
            .ok_or(SnapshotError::Malformed("snapshot budget"))?;
        if values > MAX_SNAPSHOT_DENSE_VALUES || total_text_bytes > MAX_SNAPSHOT_DENSE_TEXT_BYTES {
            return Err(SnapshotError::Malformed("snapshot budget"));
        }
        Ok((values, total_text_bytes))
    })?;
    Ok(())
}

pub(super) fn map_snapshot_budget_after_replace_with_retired(
    maps: &StringMaps,
    retired: &IndexMap<u64, StringMap>,
    name: &EraString,
    replacement: &StringMap,
    preserve_old: bool,
) -> Option<(usize, usize)> {
    let old = maps.get(name);
    let entries = string_maps_snapshot_entries_with_retired(maps, retired)?
        .checked_sub(if preserve_old {
            0
        } else {
            old.map_or(0, StringMap::len)
        })?
        .checked_add(replacement.len())?;
    let old_name_bytes = if old.is_some() {
        name.utf16_len().checked_mul(2)?
    } else {
        0
    };
    let old_bytes = if preserve_old {
        old_name_bytes
    } else {
        old.map_or(Some(0), |map| string_map_snapshot_bytes(name, map))?
    };
    let bytes = string_maps_snapshot_bytes_with_retired(maps, retired)?
        .checked_sub(old_bytes)?
        .checked_add(string_map_snapshot_bytes(name, replacement)?)?;
    Some((entries, bytes))
}

fn string_map_snapshot_bytes(name: &EraString, map: &StringMap) -> Option<usize> {
    map.iter()
        .try_fold(name.utf16_len().checked_mul(2)?, |bytes, (key, value)| {
            bytes
                .checked_add(key.utf16_len().checked_mul(2)?)?
                .checked_add(value.utf16_len().checked_mul(2)?)
        })
}

pub(super) fn data_table_snapshot_budget_after_replace_with_retired(
    tables: &DataTables,
    retired: &IndexMap<u64, DataTable>,
    name: &EraString,
    replacement: &DataTable,
    preserve_old: bool,
) -> Option<(usize, usize, usize, usize)> {
    let old = tables.get(name);
    let old_rows = if preserve_old {
        0
    } else {
        old.map_or(0, |table| table.rows.len())
    };
    let old_cells = if preserve_old {
        0
    } else {
        old.map_or(0, |table| {
            table.rows.len().saturating_mul(table.columns.len())
        })
    };
    let old_name_bytes = if old.is_some() {
        name.utf16_len().checked_mul(2)?
    } else {
        0
    };
    let old_allocation_bytes = old.map_or(Some(0), DataTable::allocation_bytes)?;
    let old_bytes = if preserve_old {
        old_name_bytes
    } else {
        old_name_bytes.checked_add(old_allocation_bytes)?
    };
    let (mut rows, mut cells, mut bytes) = (0_usize, 0_usize, 0_usize);
    for (table_name, table) in tables {
        rows = rows.checked_add(table.rows.len())?;
        cells = cells.checked_add(table.rows.len().checked_mul(table.columns.len())?)?;
        bytes = bytes
            .checked_add(table_name.utf16_len().checked_mul(2)?)?
            .checked_add(table.allocation_bytes()?)?;
    }
    for table in retired.values() {
        rows = rows.checked_add(table.rows.len())?;
        cells = cells.checked_add(table.rows.len().checked_mul(table.columns.len())?)?;
        bytes = bytes.checked_add(table.allocation_bytes()?)?;
    }
    rows = rows
        .checked_sub(old_rows)?
        .checked_add(replacement.rows.len())?;
    cells = cells.checked_sub(old_cells)?.checked_add(
        replacement
            .rows
            .len()
            .checked_mul(replacement.columns.len())?,
    )?;
    bytes = bytes
        .checked_sub(old_bytes)?
        .checked_add(name.utf16_len().checked_mul(2)?)?
        .checked_add(replacement.allocation_bytes()?)?;
    let count = tables
        .len()
        .checked_add(retired.len())?
        .checked_sub(usize::from(old.is_some() && !preserve_old))?
        .checked_add(1)?;
    Some((count, rows, cells, bytes))
}

pub(super) fn data_table_current_budget(
    tables: &DataTables,
    retired: &IndexMap<u64, DataTable>,
) -> Option<(usize, usize, usize)> {
    let (rows, cells, bytes) = tables.iter().try_fold(
        (0_usize, 0_usize, 0_usize),
        |(rows, cells, bytes), (name, table)| {
            Some((
                rows.checked_add(table.rows.len())?,
                cells.checked_add(table.rows.len().checked_mul(table.columns.len())?)?,
                bytes
                    .checked_add(name.utf16_len().checked_mul(2)?)?
                    .checked_add(table.allocation_bytes()?)?,
            ))
        },
    )?;
    retired
        .values()
        .try_fold((rows, cells, bytes), |(rows, cells, bytes), table| {
            Some((
                rows.checked_add(table.rows.len())?,
                cells.checked_add(table.rows.len().checked_mul(table.columns.len())?)?,
                bytes.checked_add(table.allocation_bytes()?)?,
            ))
        })
}

pub(super) fn data_table_capture_budget(
    captures: &BTreeMap<u64, DataTableRowCapture>,
) -> Option<(usize, usize, usize)> {
    captures.values().try_fold(
        (0_usize, 0_usize, 0_usize),
        |(rows, cells, bytes), capture| {
            let bytes = bytes
                .checked_add(std::mem::size_of::<(u64, DataTableRowCapture)>())?
                .checked_add(crate::data_table::era_string_allocation_bytes(
                    &capture.name,
                )?)?;
            match &capture.detached {
                Some(row) => Some((
                    rows.checked_add(1)?,
                    cells.checked_add(row.values.len())?,
                    bytes.checked_add(row.allocation_bytes()?)?,
                )),
                None => Some((rows, cells, bytes)),
            }
        },
    )
}

pub(super) fn xml_documents_snapshot_bytes(documents: &XmlDocuments) -> Option<usize> {
    documents.iter().try_fold(0_usize, |total, (name, xml)| {
        total.checked_add(xml_document_snapshot_bytes(name, xml)?)
    })
}

pub(super) fn xml_retired_documents_snapshot_bytes(
    documents: &XmlRetiredDocuments,
) -> Option<usize> {
    documents
        .iter()
        .try_fold(0_usize, |total, (id, (name, xml))| {
            total
                .checked_add(std::mem::size_of_val(id))?
                .checked_add(name.utf16_len().checked_mul(2)?)?
                .checked_add(xml.len())
        })
}

fn xml_document_snapshot_bytes(name: &EraString, xml: &str) -> Option<usize> {
    name.utf16_len().checked_mul(2)?.checked_add(xml.len())
}

pub(super) fn xml_snapshot_bytes_after_replace(
    documents: &XmlDocuments,
    name: &EraString,
    xml: &str,
) -> Option<usize> {
    let total = xml_documents_snapshot_bytes(documents)?;
    let old_bytes = match documents.get(name) {
        Some(old) => xml_document_snapshot_bytes(name, old)?,
        None => 0,
    };
    total
        .checked_sub(old_bytes)?
        .checked_add(xml_document_snapshot_bytes(name, xml)?)
}

fn validate_runtime_strings(
    snapshot: &VmSnapshot,
    program: &Program,
    metadata: &RuntimeMetadata,
) -> Result<(), SnapshotError> {
    let strings = if snapshot.runtime_string_base.is_some() {
        snapshot.runtime_strings.as_slice()
    } else {
        let Some(strings) = snapshot.runtime_strings.get(program.strings.len()..) else {
            return Err(SnapshotError::Malformed("runtime string table"));
        };
        strings
    };
    validate_runtime_string_budget(strings.iter().map(String::as_str))?;
    let mut seen = HashSet::with_capacity(strings.len());
    for value in strings {
        if metadata.dynamic_strings.id(value).is_some() || !seen.insert(value) {
            return Err(SnapshotError::Malformed("runtime string table"));
        }
    }
    Ok(())
}

pub(super) fn validate_runtime_string_budget<'a>(
    mut strings: impl Iterator<Item = &'a str>,
) -> Result<(), SnapshotError> {
    let (count, bytes) = strings
        .try_fold((0_usize, 0_usize), |(count, bytes), value| {
            Some((count.checked_add(1)?, bytes.checked_add(value.len())?))
        })
        .ok_or(SnapshotError::Malformed("snapshot budget"))?;
    if count > MAX_DYNAMIC_RUNTIME_STRINGS || bytes > MAX_SNAPSHOT_RUNTIME_STRING_BYTES {
        return Err(SnapshotError::Malformed("snapshot budget"));
    }
    Ok(())
}

fn validate_pending_integer_target(
    variable: VariableId,
    target_len: usize,
    program: &Program,
) -> Result<(), SnapshotError> {
    let Some(layout) = program.variable_layouts.get(variable as usize) else {
        return Err(SnapshotError::Malformed("pending expression"));
    };
    let valid_layout = layout.value_type == ValueType::Integer
        && !layout.constant
        && !layout.forbidden
        && layout.computed == ComputedVariable::None;
    let rank = layout.dimensions.len() + usize::from(layout.character);
    let valid_rank = if layout.character {
        target_len <= rank && (layout.dynamic || layout.dimensions.len() <= 1 || target_len == rank)
    } else {
        layout.dynamic
            || (target_len <= rank
                && (layout.dimensions.len() <= 1 || target_len == layout.dimensions.len()))
    };
    if !valid_layout || !valid_rank {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    Ok(())
}

fn validate_pending_array_slice(
    variable: VariableId,
    prefix: &[i64],
    length: usize,
    snapshot: &VmSnapshot,
    program: &Program,
) -> Result<(), SnapshotError> {
    let Some(layout) = program.variable_layouts.get(variable as usize) else {
        return Err(SnapshotError::Malformed("pending expression"));
    };
    if layout.dimensions.len() != 1
        || layout.dimensions[0] as usize != length
        || layout.constant
        || layout.forbidden
        || layout.computed != ComputedVariable::None
        || prefix.len() != usize::from(layout.character)
        || (layout.character
            && prefix
                .first()
                .is_none_or(|slot| *slot < 0 || *slot >= i64::from(snapshot.character_count)))
    {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    Ok(())
}

fn validate_pending_array_target(
    variable: VariableId,
    target_len: usize,
    program: &Program,
) -> Result<(), SnapshotError> {
    let Some(layout) = program.variable_layouts.get(variable as usize) else {
        return Err(SnapshotError::Malformed("pending expression"));
    };
    if layout.dimensions.len() != 1
        || layout.constant
        || layout.forbidden
        || layout.computed != ComputedVariable::None
        || target_len > 1 + usize::from(layout.character)
        || (!layout.character && target_len > 1)
    {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    Ok(())
}

fn pending_indices_in_bounds(
    indices: &[i64],
    layout: &brera_core::VariableLayout,
    character_count: u32,
) -> bool {
    let indices = if layout.character {
        let Some((&character, indices)) = indices.split_first() else {
            return false;
        };
        if character < 0 || character >= i64::from(character_count) {
            return false;
        }
        indices
    } else {
        indices
    };
    indices.len() <= layout.dimensions.len()
        && indices
            .iter()
            .zip(&layout.dimensions)
            .all(|(&index, &length)| index >= 0 && index < i64::from(length))
}

fn pending_frame_variables(program: &Program, function: Option<u32>) -> Vec<VariableId> {
    let mut variables = ["ARG", "ARGS", "LOCAL", "LOCALS"]
        .into_iter()
        .filter_map(|name| {
            program
                .variables
                .iter()
                .position(|candidate| candidate == name)
                .map(|variable| variable as VariableId)
        })
        .collect::<Vec<_>>();
    if let Some(function) = function.and_then(|id| program.function(id)) {
        variables.extend(function.local_variables.iter().copied().filter(|variable| {
            program
                .variable_layouts
                .get(*variable as usize)
                .is_some_and(|layout| layout.dynamic || layout.reference)
        }));
    }
    variables
}

fn pending_frame_initializers(program: &Program, function: u32) -> Option<Vec<VariableId>> {
    let variables = pending_frame_variables(program, Some(function));
    program.function(function)?;
    Some(
        variables
            .into_iter()
            .filter(|variable| {
                program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| !layout.reference && !layout.initial_values.is_empty())
            })
            .collect(),
    )
}

fn validate_pending_frame_state(
    snapshot: &VmSnapshot,
    program: &Program,
    function: Option<u32>,
    states: &[FrameVariableState],
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    let storages = snapshot
        .reference_storages
        .iter()
        .map(|storage| (storage.id, &storage.state))
        .collect::<HashMap<_, _>>();
    let allowed = pending_frame_variables(program, function);
    if states.len() != allowed.len() {
        return Err(SnapshotError::Malformed("pending frame initializer state"));
    }
    let mut remaining = allowed.into_iter().collect::<HashSet<_>>();
    if remaining.len() != states.len() {
        return Err(SnapshotError::Malformed("pending frame initializer state"));
    }
    for state in states {
        if !remaining.remove(&state.variable) {
            return Err(SnapshotError::Malformed("pending frame initializer state"));
        }
        validate_frame_variable_state(snapshot, program, state, &storages, false, for_steps)
            .map_err(|_| SnapshotError::Malformed("pending frame initializer state"))?;
    }
    Ok(())
}

fn validate_pending_call_arguments(
    values: &[Option<PreparedCallArgument>],
    target: &brera_core::Function,
    program: &Program,
) -> Result<Vec<VariableId>, SnapshotError> {
    if values.len() != target.parameters.len() {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    }
    let mut references = Vec::new();
    for (parameter, value) in target.parameters.iter().zip(values) {
        let Some(layout) = program
            .variable_layouts
            .get(parameter.target.variable as usize)
        else {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        };
        match value {
            None if !layout.reference
                && (parameter.default.is_some()
                    || program
                        .project_config
                        .runtime_flag("CompatiFuncArgOptional")) => {}
            None => return Err(SnapshotError::Malformed("pending frame initializer call")),
            Some(PreparedCallArgument::Value(value)) => {
                if layout.reference || !value_matches_layout(value, layout) {
                    return Err(SnapshotError::Malformed("pending frame initializer call"));
                }
            }
            Some(PreparedCallArgument::Reference(source)) => {
                if !layout.reference {
                    return Err(SnapshotError::Malformed("pending frame initializer call"));
                }
                let Some(source_layout) = program.variable_layouts.get(*source as usize) else {
                    return Err(SnapshotError::Malformed("pending frame initializer call"));
                };
                if source_layout.character
                    || source_layout.constant
                    || source_layout.computed != ComputedVariable::None
                    || source_layout.dimensions.is_empty()
                    || source_layout.value_type != layout.value_type
                    || source_layout.dimensions.len() != layout.dimensions.len()
                {
                    return Err(SnapshotError::Malformed("pending frame initializer call"));
                }
                references.push(*source);
            }
        }
    }
    Ok(references)
}

fn validate_pending_frame_initializer(
    snapshot: &VmSnapshot,
    program: &Program,
    call: &FrameInitializationCall,
    variables: &[VariableId],
    (variable_index, value_index): (usize, usize),
    expressions: &[ExprCode],
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    if let FrameInitializationCall::Startup { function } = call {
        let Some(target) = program.function(*function) else {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        };
        let Some(expected_variables) = pending_frame_initializers(program, *function) else {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        };
        if !target.callable
            || program.entry != Some(*function)
            || snapshot.current_function != Some(*function)
            || snapshot.pc != target.entry
            || !snapshot.call_stack.is_empty()
            || variables != expected_variables.as_slice()
            || variable_index >= variables.len()
            || expressions.len() != 1
            || program
                .variable_layouts
                .get(variables[variable_index] as usize)
                .is_none_or(|layout| value_index >= layout.initial_values.len())
        {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        }
        return Ok(());
    }
    if let FrameInitializationCall::Dispatch {
        function,
        caller_function,
        frame_state,
        return_pc,
        event_dispatch,
        event_single,
        dispatch_remaining,
        expression_return_type,
        dispatch_terminal: _,
        ..
    } = call
    {
        let Some(target) = program.function(*function) else {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        };
        let Some(expected_variables) = pending_frame_initializers(program, *function) else {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        };
        if !target.callable
            || target.return_type.is_some()
            || variables != expected_variables.as_slice()
            || variable_index >= variables.len()
            || expressions.len() != 1
            || program
                .variable_layouts
                .get(variables[variable_index] as usize)
                .is_none_or(|layout| value_index >= layout.initial_values.len())
            || *event_single && (!*event_dispatch || !target.event_single)
            || expression_return_type.is_some()
            || dispatch_remaining.iter().any(|queued| {
                *queued != DISPATCH_STAGE
                    && program
                        .function(*queued)
                        .is_none_or(|function| !function.callable)
            })
        {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        }
        if caller_function.is_none() {
            if !frame_state.is_empty() || *return_pc != 0 {
                return Err(SnapshotError::Malformed("pending frame initializer call"));
            }
        } else {
            let caller = *caller_function;
            if !function_contains_return_pc(program, caller.unwrap_or_default(), *return_pc) {
                return Err(SnapshotError::Malformed("pending frame initializer call"));
            }
            validate_pending_frame_state(snapshot, program, caller, frame_state, for_steps)?;
        }
        return Ok(());
    }
    let (function, values, frame_state, references, tail_references) = match call {
        FrameInitializationCall::Statement {
            function,
            values,
            frame_state,
            reference_sources,
            tail_reference_sources,
            ..
        } => (
            *function,
            values,
            frame_state,
            reference_sources,
            Some(tail_reference_sources.as_slice()),
        ),
        FrameInitializationCall::Expression {
            function,
            values,
            frame_state,
            reference_sources,
            ..
        } => (*function, values, frame_state, reference_sources, None),
        FrameInitializationCall::Dispatch { .. } => unreachable!(),
        FrameInitializationCall::Startup { .. } => unreachable!(),
    };
    let Some(target) = program.function(function) else {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    };
    if !target.callable || target.event && !program.project_config.runtime_flag("CompatiCallEvent")
    {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    }
    let Some(expected_variables) = pending_frame_initializers(program, function) else {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    };
    if variables != expected_variables.as_slice() || variable_index >= variables.len() {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    }
    let Some(layout) = program
        .variable_layouts
        .get(variables[variable_index] as usize)
    else {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    };
    if expressions.len() != 1 || value_index >= layout.initial_values.len() {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    }
    let expected_references = validate_pending_call_arguments(values, target, program)?;
    let expected_tail_references = match call {
        FrameInitializationCall::Statement { tail: true, .. } => expected_references
            .iter()
            .filter(|source| frame_state.iter().any(|state| state.variable == **source))
            .copied()
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    if references != expected_references.as_slice()
        || match call {
            FrameInitializationCall::Statement { .. } => {
                tail_references != Some(expected_tail_references.as_slice())
            }
            FrameInitializationCall::Expression { .. } => tail_references.is_some(),
            FrameInitializationCall::Dispatch { .. } => unreachable!(),
            FrameInitializationCall::Startup { .. } => unreachable!(),
        }
    {
        return Err(SnapshotError::Malformed("pending frame initializer call"));
    }
    validate_pending_frame_state(
        snapshot,
        program,
        snapshot.current_function,
        frame_state,
        for_steps,
    )?;
    match call {
        FrameInitializationCall::Expression {
            return_type,
            stop_depth,
            resume_after_host,
            ..
        } => {
            if target.event
                || target.return_type != Some(*return_type)
                || *stop_depth != snapshot.call_stack.len()
                || !resume_after_host
            {
                return Err(SnapshotError::Malformed("pending frame initializer call"));
            }
        }
        FrameInitializationCall::Statement { .. } if target.return_type.is_some() => {
            return Err(SnapshotError::Malformed("pending frame initializer call"));
        }
        FrameInitializationCall::Statement { .. } => {}
        FrameInitializationCall::Dispatch { .. } => unreachable!(),
        FrameInitializationCall::Startup { .. } => unreachable!(),
    }
    Ok(())
}

fn validate_pending_values_continuation(
    continuation: &ExpressionContinuation,
    expressions: &[ExprCode],
    values: &[Value],
    snapshot: &VmSnapshot,
    program: &Program,
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    match continuation {
        ExpressionContinuation::SaveDataSlot { description } => {
            if expressions.len() != 1 || !values.is_empty() || !program.code.iter().any(|instruction| {
                matches!(instruction, Instruction::SaveData(data) if expressions[0] == data.slot && *description == data.description)
            }) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::SaveDataDescription { slot } => {
            if !(0..=i64::from(i32::MAX)).contains(slot) || expressions.len() != 1 || !values.is_empty() || !program.code.iter().any(|instruction| {
                matches!(instruction, Instruction::SaveData(data) if expressions[0] == data.description)
            }) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::SaveCharaStage { expressions: operands, next, values: collected, character_count, seen } => {
            let valid = *next > 0
                && *next <= operands.len()
                && operands.len() >= 2
                && expressions == &operands[*next - 1..*next]
                && values.is_empty()
                && collected.len() == *next - 1
                && character_count.is_some() == (collected.len() >= 2)
                && (character_count.is_some() || seen.is_empty())
                && character_count.is_none_or(|count| {
                    count as usize <= crate::MAX_CHARACTERS
                        && collected[2..].iter().all(|value| matches!(value, Value::Int(slot) if u32::try_from(*slot).is_ok_and(|slot| slot < count)))
                        && collected[2..].iter().map(|value| value.as_int() as u32).collect::<std::collections::BTreeSet<_>>() == *seen
                        && seen.len() == collected.len() - 2
                })
                && program.code.iter().any(|instruction| match instruction {
                    Instruction::SaveChara(data) => {
                        operands[0] == data.name && operands[1] == data.description && operands[2..] == data.characters
                    }
                    _ => false,
                });
            if !valid {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::PrintData {
            expressions: choice,
            next,
            newline,
            wait,
            kana,
            default_color,
        } => {
            let valid = *next > 0
                && *next <= choice.len()
                && expressions == &choice[*next - 1..*next]
                && values.is_empty()
                && program.code.iter().any(|instruction| match instruction {
                    Instruction::PrintData(data) => {
                        data.choices.iter().any(|candidate| candidate == choice)
                            && data.newline == *newline
                            && data.wait == *wait
                            && data.kana == *kana
                            && data.default_color == *default_color
                    }
                    _ => false,
                });
            if !valid {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::PickupCharacters {
            expressions: operands,
            allow_negative,
            next,
            slots,
            initial_count,
        } => {
            let valid = *next > 0
                && *next <= operands.len()
                && operands.len() == allow_negative.len()
                && expressions == &operands[*next - 1..*next]
                && values.is_empty()
                && *initial_count as usize <= crate::MAX_CHARACTERS
                && slots.len() < *next
                && slots.iter().all(|slot| *slot < *initial_count)
                && slots.iter().copied().collect::<HashSet<_>>().len() == slots.len()
                && program.code.iter().any(|instruction| match instruction {
                    Instruction::PickupCharacters(data) => {
                        data.values == *operands && data.allow_negative == *allow_negative
                    }
                    _ => false,
                });
            if !valid {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::PrintDataTarget {
            variable,
            selected,
            expressions: choice,
            newline,
            wait,
            kana,
            default_color,
        } => {
            let valid = usize::try_from(*selected).ok().is_some_and(|selected| {
                program.code.iter().any(|instruction| match instruction {
                    Instruction::PrintData(data) => {
                        data.target.as_ref().is_some_and(|target| {
                            target.variable == *variable && target.indices == expressions
                        }) && data.choices.get(selected) == Some(choice)
                            && data.newline == *newline
                            && data.wait == *wait
                            && data.kana == *kana
                            && data.default_color == *default_color
                    }
                    _ => false,
                })
            });
            if !valid {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::LoopTest {
            targets,
            read,
            jump,
        } => {
            if targets.is_empty()
                || targets.len() + read.len() != 3
                || targets[0].indices != expressions
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            let valid = program.code.iter().any(|instruction| {
                let Instruction::JumpIfLoopEnd(loop_test) = instruction else {
                    return false;
                };
                let original = [&loop_test.variable, &loop_test.end, &loop_test.step];
                loop_test.target == *jump
                    && original[read.len()..].iter().copied().eq(targets.iter())
                    && original[..read.len()].iter().zip(read).all(
                        |(target, (variable, indices))| {
                            let Some(layout) = program.variable_layouts.get(*variable as usize)
                            else {
                                return false;
                            };
                            let Some(source) =
                                program.variable_layouts.get(target.variable as usize)
                            else {
                                return false;
                            };
                            (target.variable == *variable || source.reference)
                                && layout.value_type == ValueType::Integer
                                && if layout.character {
                                    indices.len() == layout.dimensions.len() + 1
                                        && pending_indices_in_bounds(
                                            indices,
                                            layout,
                                            snapshot.character_count,
                                        )
                                } else {
                                    indices.len() == target.indices.len()
                                }
                        },
                    )
            });
            if !valid {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::UpdateTargetFirst {
            variable, target, ..
        } => {
            if program.variable_layouts.get(*variable as usize).is_none()
                || expressions.len() != target.len()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::UpdateRhsFirst { variable, .. } => {
            if program.variable_layouts.get(*variable as usize).is_none() || expressions.len() != 1
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::UpdateReadRhs {
            variable, current, ..
        } => {
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if expressions.len() != 1
                || !values.is_empty()
                || !value_matches_layout(current, layout)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::UpdateReadWrite {
            variable,
            target,
            right,
            ..
        } => {
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if expressions.len() != target.len() || !value_matches_layout(right, layout) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::UpdateWrite { variable, value } => {
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if !value_matches_layout(value, layout) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::Times {
            variable,
            index_count,
            denominator,
        } => {
            validate_pending_integer_target(*variable, *index_count, program)?;
            if *denominator <= 0 || index_count.checked_add(1) != Some(expressions.len()) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::TimesTarget {
            variable,
            target,
            denominator,
            static_factor,
            ..
        } => {
            validate_pending_integer_target(*variable, target.len(), program)?;
            if *denominator <= 0
                || static_factor.is_some_and(|factor| !f64::from_bits(factor).is_finite())
                || target.len() != expressions.len()
                || values.len() > target.len()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::TimesRead {
            variable,
            target,
            indices,
            denominator,
            static_factor,
        } => {
            validate_pending_integer_target(*variable, target.len(), program)?;
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            let normalized_len = if layout.character {
                layout.dimensions.len() + 1
            } else {
                target.len()
            };
            if *denominator <= 0
                || static_factor.is_some_and(|factor| !f64::from_bits(factor).is_finite())
                || expressions.len() != 1
                || indices.len() != normalized_len
                || !values.is_empty()
                || !pending_indices_in_bounds(indices, layout, snapshot.character_count)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::TimesWrite { variable, value } => {
            validate_pending_integer_target(*variable, expressions.len(), program)?;
            if !matches!(value, Value::Int(_)) || values.len() > expressions.len() {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::BitUpdateExpression {
            variable,
            target,
            bits,
            next,
            ..
        } => {
            validate_pending_integer_target(*variable, target.len(), program)?;
            if bits.is_empty() || *next == 0 || *next > bits.len() || expressions.len() != 1 {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::BitUpdateTarget { variable, bits, .. } => {
            validate_pending_integer_target(*variable, expressions.len(), program)?;
            if bits.is_empty() {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::BitUpdateBit {
            variable,
            indices,
            bits,
            next,
            ..
        } => {
            validate_pending_integer_target(*variable, indices.len(), program)?;
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if bits.is_empty()
                || *next == 0
                || *next > bits.len()
                || expressions.len() != 1
                || !pending_indices_in_bounds(indices, layout, snapshot.character_count)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::BitUpdateRead {
            variable,
            target,
            bit,
            bits,
            next,
            ..
        } => {
            validate_pending_integer_target(*variable, target.len(), program)?;
            if !(0..64).contains(bit)
                || bits.is_empty()
                || *next == 0
                || *next > bits.len()
                || target.len() != expressions.len()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::BitUpdateWrite {
            variable,
            target,
            value,
            bits,
            next,
            ..
        } => {
            validate_pending_integer_target(*variable, target.len(), program)?;
            if !matches!(value, Value::Int(_))
                || bits.is_empty()
                || *next == 0
                || *next > bits.len()
                || target.len() != expressions.len()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::SwapLeft {
            left_variable,
            right,
        } => {
            let Some(left) = program.variable_layouts.get(*left_variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if expressions.len() > left.dimensions.len() + usize::from(left.character)
                || program
                    .variable_layouts
                    .get(right.variable as usize)
                    .is_none()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::SwapRight {
            left_variable,
            left_values,
            right_variable,
        } => {
            let (Some(left), Some(right)) = (
                program.variable_layouts.get(*left_variable as usize),
                program.variable_layouts.get(*right_variable as usize),
            ) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if left_values.len() > left.dimensions.len() + usize::from(left.character)
                || expressions.len() > right.dimensions.len() + usize::from(right.character)
                || (left.character && !matches!(left_values.first(), Some(Value::Int(_))))
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayRemove {
            variable,
            index_count,
        } => {
            validate_pending_array_target(*variable, *index_count, program)?;
            if expressions.len() != *index_count + 2 {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArraySortStart {
            variable,
            index_count,
            has_start,
            ..
        } => {
            validate_pending_array_target(*variable, *index_count, program)?;
            if expressions.len() != *index_count + usize::from(*has_start) {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArraySortCount {
            variable,
            index_count,
            has_start,
            preceding,
            ..
        } => {
            validate_pending_array_target(*variable, *index_count, program)?;
            let layout = &program.variable_layouts[*variable as usize];
            if expressions.len() != 1
                || !values.is_empty()
                || preceding.len() != *index_count + usize::from(*has_start)
                || (layout.character && !matches!(preceding.first(), Some(Value::Int(_))))
                || (*has_start && (preceding[*index_count].as_int() as i32) < 0)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftTarget { variable, .. } => {
            validate_pending_array_target(*variable, expressions.len(), program)?;
            if values.len() >= expressions.len() {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftAmount {
            variable,
            prefix,
            length,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            if expressions.len() != 1 || !values.is_empty() {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftApply {
            variable,
            prefix,
            length,
            shift,
            has_start,
            has_count,
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            let expected = 1 + usize::from(*has_start) + usize::from(*has_count);
            if expressions.len() != expected || values.len() >= expressions.len() || *shift == 0 {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftStart {
            variable,
            prefix,
            length,
            shift,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            if expressions.len() != 1
                || !values.is_empty()
                || *shift == 0
                || i32::try_from(*shift).is_err()
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftCount {
            variable,
            prefix,
            length,
            shift,
            has_count,
            start,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            if expressions.len() != 1
                || !values.is_empty()
                || *shift == 0
                || i32::try_from(*shift).is_err()
                || !*has_count
                || *start < 0
                || *start > i64::from(i32::MAX)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftFillAfterRange {
            variable,
            prefix,
            length,
            start,
            count,
            shift,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            if expressions.len() != 1
                || !values.is_empty()
                || *shift == 0
                || i32::try_from(*shift).is_err()
                || *start < 0
                || *start > i64::from(i32::MAX)
                || count.is_some_and(|count| count <= 0 || count > i64::from(i32::MAX))
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftRange {
            variable,
            prefix,
            length,
            shift,
            has_start,
            has_count,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            let expected = usize::from(*has_start) + usize::from(*has_count);
            if expressions.len() != expected || values.len() >= expressions.len() || *shift == 0 {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::ArrayShiftFill {
            variable,
            prefix,
            length,
            start,
            end,
            ..
        } => {
            validate_pending_array_slice(*variable, prefix, *length, snapshot, program)?;
            if expressions.len() != 1 || !values.is_empty() || *start > *end || *end > *length {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        ExpressionContinuation::FrameInitializer {
            call,
            variables,
            variable_index,
            value_index,
        } => {
            if values.len() >= expressions.len() {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            validate_pending_frame_initializer(
                snapshot,
                program,
                call,
                variables,
                (*variable_index, *value_index),
                expressions,
                for_steps,
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn valid_row_id_frame(
    frame: &super::expression_machine::ExpressionFrame,
    top: Option<&super::expression_machine::ExpressionFrame>,
    waiting: bool,
    no_host_wait: bool,
) -> bool {
    top.is_some_and(|top| std::ptr::eq(top, frame))
        && frame.code.is_empty()
        && frame.pc == 0
        && ((waiting && frame.stack.is_empty())
            || (no_host_wait && matches!(frame.stack.as_slice(), [Value::Int(_)])))
}

fn validate_pending_expressions(
    snapshot: &VmSnapshot,
    program: &Program,
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    let row_id_wait = snapshot.host_wait.as_ref().is_some_and(|wait| {
        matches!(
            wait.continuation,
            HostContinuation::ExpressionDataTableRowId
        )
    });
    let top_frame = snapshot
        .pending_expressions
        .last()
        .and_then(|pending| pending.machine().frames.last());
    if row_id_wait
        && !top_frame.is_some_and(|frame| {
            matches!(
                frame.sink,
                ExpressionSink::DataTableRowWriteReserved { .. }
                    | ExpressionSink::DataTableRowPairsReserved { .. }
            )
        })
    {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    let mut referenced_maps = HashSet::new();
    let mut referenced_tables = HashSet::new();
    let mut referenced_captures = HashSet::new();
    for pending in &snapshot.pending_expressions {
        for frame in &pending.machine().frames {
            super::collection_builtin::collect_receiver_generations(
                &frame.sink,
                &mut referenced_maps,
                &mut referenced_tables,
            );
            super::collection_builtin::collect_data_table_row_captures(
                &frame.sink,
                &mut referenced_captures,
            );
        }
    }
    if referenced_captures.len() != snapshot.data_table_row_captures.len()
        || snapshot.data_table_row_captures.is_empty()
            != (snapshot.next_data_table_row_capture == 0)
    {
        return Err(SnapshotError::Malformed("DataTable row captures"));
    }
    for (token, capture) in &snapshot.data_table_row_captures {
        if *token == 0
            || *token > snapshot.next_data_table_row_capture
            || capture.generation == 0
            || !referenced_captures.contains(token)
        {
            return Err(SnapshotError::Malformed("DataTable row captures"));
        }
        let table = if snapshot.data_table_generations.get(&capture.name).copied()
            == Some(capture.generation)
        {
            snapshot.data_tables.get(&capture.name)
        } else {
            snapshot.retired_data_tables.get(&capture.generation)
        }
        .ok_or(SnapshotError::Malformed("DataTable row captures"))?;
        if let Some(row) = &capture.detached {
            if !table.validate_detached_row(row)
                || !matches!(row.values.first(), Some(Some(DataValue::Int(id))) if *id == capture.id)
            {
                return Err(SnapshotError::Malformed("DataTable row captures"));
            }
        } else if table.row_by_id(capture.id).is_none() {
            return Err(SnapshotError::Malformed("DataTable row captures"));
        }
        referenced_tables.insert(capture.generation);
    }
    if let Some(HostContinuation::ExpressionDataTableRowAdd {
        generation: Some(generation),
        ..
    }) = snapshot.host_wait.as_ref().map(|wait| &wait.continuation)
    {
        referenced_tables.insert(*generation);
    }
    if referenced_maps.iter().any(|generation| {
        !snapshot
            .string_map_generations
            .values()
            .any(|current| current == generation)
            && !snapshot.retired_string_maps.contains_key(generation)
    }) || referenced_tables.iter().any(|generation| {
        !snapshot
            .data_table_generations
            .iter()
            .any(|(name, current)| current == generation && snapshot.data_tables.contains_key(name))
            && !snapshot.retired_data_tables.contains_key(generation)
    }) {
        return Err(SnapshotError::Malformed("receiver generation"));
    }
    for pending in &snapshot.pending_expressions {
        let machine = pending.machine();
        if machine.frames.is_empty()
            || machine
                .frames
                .iter()
                .any(|frame| frame.pc > frame.code.len())
            || machine
                .call
                .is_some_and(|call| call.return_depth > snapshot.call_stack.len())
        {
            return Err(SnapshotError::Malformed("pending expression"));
        }
        for frame in &machine.frames {
            match &frame.sink {
                ExpressionSink::DataTableRowWriteReserved {
                    name,
                    generation,
                    columns,
                    values,
                    ..
                } => {
                    if !generation.is_some_and(|generation| {
                        if snapshot.data_table_generations.get(name).copied() == Some(generation) {
                            snapshot.data_tables.contains_key(name)
                        } else {
                            snapshot.retired_data_tables.contains_key(&generation)
                        }
                    }) || (*columns as usize) >= program.variables.len()
                        || (*values as usize) >= program.variables.len()
                        || !valid_row_id_frame(
                            frame,
                            top_frame,
                            row_id_wait,
                            snapshot.host_wait.is_none(),
                        )
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DataTableRowPairsReserved {
                    name, generation, ..
                } => {
                    if !generation.is_some_and(|generation| {
                        if snapshot.data_table_generations.get(name).copied() == Some(generation) {
                            snapshot.data_tables.contains_key(name)
                        } else {
                            snapshot.retired_data_tables.contains_key(&generation)
                        }
                    }) || !valid_row_id_frame(
                        frame,
                        top_frame,
                        row_id_wait,
                        snapshot.host_wait.is_none(),
                    ) {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DataTableRowWriteCount {
                    set,
                    name,
                    id,
                    reserved_id,
                    generation,
                    row_capture,
                    ..
                } => {
                    if (*set && (id.is_none() || reserved_id.is_some()))
                        || (!set && (id.is_some() || reserved_id.is_none()))
                        || if *set {
                            !row_capture
                                .and_then(|token| snapshot.data_table_row_captures.get(&token))
                                .is_some_and(|capture| {
                                    capture.name == *name
                                        && Some(capture.generation) == *generation
                                        && Some(capture.id) == *id
                                })
                        } else {
                            row_capture.is_some()
                        }
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DynamicVariableSetValue { target, .. } => {
                    if target.variable as usize >= program.variables.len() {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DynamicVariableSetIndex {
                    target,
                    next,
                    values,
                    ..
                } => {
                    if target.variable as usize >= program.variables.len()
                        || *next == 0
                        || *next > target.indices.len()
                        || values.len() + 1 != *next
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::XmlWriteback {
                    target,
                    next,
                    values,
                    updated,
                    count,
                } => {
                    let valid_target = program
                        .variable_layouts
                        .get(target.variable as usize)
                        .is_some_and(|layout| layout.value_type == ValueType::String);
                    if !valid_target
                        || *next == 0
                        || *next > target.indices.len()
                        || values.len().checked_add(1) != Some(*next)
                        || *count <= 0
                        || updated.len() > MAX_SNAPSHOT_XML_BYTES
                        || crate::xml_document::validate_document_allow_empty(updated).is_err()
                    {
                        return Err(SnapshotError::Malformed("pending XML writeback"));
                    }
                    continue;
                }
                ExpressionSink::GetNumDimensionFirst { variable, .. }
                | ExpressionSink::GetNumKeyAfterDimension { variable, .. }
                | ExpressionSink::GetNumBKey { variable, .. }
                | ExpressionSink::GetNumBName { variable, .. } => {
                    if *variable as usize >= program.variables.len() {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::RegexMatchOutput { counted, .. } => {
                    if !counted.is_some_and(|count| count >= 0) {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::BuiltinArgument {
                    builtin,
                    arguments,
                    next,
                    values,
                    order,
                    ..
                } if matches!(*builtin, builtin_id::LOADTEXT | builtin_id::SAVETEXT) => {
                    if *order != BuiltinArgumentOrder::for_builtin(*builtin)
                        || *next == 0
                        || *next > arguments.len()
                        || values.len() + 1 != *next
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::FunctionArgument {
                    function,
                    jobs,
                    next,
                    values,
                } => {
                    let Some(target) = program.function(*function) else {
                        return Err(SnapshotError::Malformed("pending expression"));
                    };
                    if !target.callable
                        || target.event
                        || target.return_type.is_none()
                        || *next == 0
                        || *next > jobs.len()
                        || values.len() != target.parameters.len()
                        || jobs.iter().any(|job| job.index >= values.len())
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    let mut indices = HashSet::with_capacity(jobs.len());
                    if jobs.iter().any(|job| !indices.insert(job.index)) {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DataTableRowPairName { state }
                | ExpressionSink::DataTableRowPairValue { state, .. } => {
                    if state.id.is_none()
                        || state.next >= state.pairs.len()
                        || state.values.len() != state.next
                        || matches!(
                            &frame.sink,
                            ExpressionSink::DataTableRowPairValue {
                                expected_type: None,
                                ..
                            }
                        )
                        || if state.set {
                            !state
                                .row_capture
                                .and_then(|token| snapshot.data_table_row_captures.get(&token))
                                .is_some_and(|capture| {
                                    capture.name == state.name
                                        && Some(capture.generation) == state.generation
                                        && Some(capture.id) == state.id
                                })
                        } else {
                            state.row_capture.is_some()
                        }
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::DataTableCellSetValue {
                    row_capture,
                    expected_type,
                    ..
                } => {
                    if expected_type.is_none()
                        || !snapshot.data_table_row_captures.contains_key(row_capture)
                    {
                        return Err(SnapshotError::Malformed("DataTable row captures"));
                    }
                    continue;
                }
                ExpressionSink::BinaryRightFirst { operation, right } => {
                    if !matches!(operation, BinaryOp::Div | BinaryOp::Rem) || right.as_int() == 0 {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    continue;
                }
                ExpressionSink::BuiltinGraphicsGuard {
                    expression,
                    sink,
                    failure,
                    ..
                } => {
                    if expression.is_empty() || !matches!(*failure, -1 | 0) {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    match sink.as_ref() {
                        ExpressionSink::BuiltinArgument {
                            arguments,
                            next,
                            values,
                            ..
                        } if *next <= arguments.len() && values.len() <= arguments.len() => {}
                        ExpressionSink::BuiltinColorMatrix {
                            expressions,
                            argument_count,
                            next,
                            values,
                            ..
                        } if *argument_count <= expressions.len()
                            && *next <= expressions.len()
                            && values.len() <= expressions.len() => {}
                        _ => return Err(SnapshotError::Malformed("pending expression")),
                    }
                    continue;
                }
                ExpressionSink::StatementGraphicsArgument { state } => {
                    validate_statement_graphics_state(state, false)?;
                    continue;
                }
                ExpressionSink::StatementGraphicsGuard {
                    state,
                    expect_created: _,
                    failure,
                } => {
                    if !matches!(*failure, -1 | 0) {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                    validate_statement_graphics_state(state, true)?;
                    continue;
                }
                ExpressionSink::StatementGraphicsResult => continue,
                ExpressionSink::DynamicVarSetApply { .. } => {}
                _ => continue,
            }
            let ExpressionSink::DynamicVarSetApply {
                variable,
                prefix,
                dimensions,
                value,
                first,
                last,
                flat,
                index,
                set_all,
            } = &frame.sink
            else {
                continue;
            };
            let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if layout.dimensions.is_empty()
                || layout.constant
                || layout.forbidden
                || layout.computed != ComputedVariable::None
                || !value_matches_layout(value, layout)
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            let character_offset = usize::from(layout.character);
            let prefix_dimensions = &layout.dimensions[..layout.dimensions.len() - 1];
            let expected_prefix_len =
                character_offset + if *set_all { 0 } else { prefix_dimensions.len() };
            let dimensions_match = if *set_all {
                dimensions.as_slice() == prefix_dimensions
            } else {
                dimensions.is_empty()
            };
            if prefix.len() != expected_prefix_len || !dimensions_match {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            if layout.character
                && prefix.first().is_none_or(|character| {
                    *character < 0 || *character >= i64::from(snapshot.character_count)
                })
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            if prefix[character_offset..]
                .iter()
                .zip(prefix_dimensions)
                .any(|(index, length)| *index < 0 || *index >= i64::from(*length))
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            let last_dimension = i64::from(*layout.dimensions.last().unwrap_or(&0));
            if *first < 0
                || *last <= *first
                || *last > last_dimension
                || *index < *first
                || *index >= *last
            {
                return Err(SnapshotError::Malformed("pending expression"));
            }
            let Some(prefix_count) = dimensions.iter().try_fold(1_usize, |length, dimension| {
                length.checked_mul(*dimension as usize)
            }) else {
                return Err(SnapshotError::Malformed("pending expression"));
            };
            if *flat >= prefix_count {
                return Err(SnapshotError::Malformed("pending expression"));
            }
        }
        match pending {
            PendingExpression::Return {
                expressions,
                next,
                values,
                ..
            } => {
                if *next == 0
                    || *next > expressions.len()
                    || values.len().checked_add(1) != Some(*next)
                {
                    return Err(SnapshotError::Malformed("pending expression"));
                }
            }
            PendingExpression::Values {
                expressions,
                next,
                values,
                continuation,
                ..
            } => {
                let graphics_statement = matches!(
                    continuation.as_ref(),
                    ExpressionContinuation::GraphicsStatementDone
                );
                if graphics_statement {
                    if !expressions.is_empty() || *next != 0 || !values.is_empty() {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                } else if *next == 0
                    || *next > expressions.len()
                    || values.len().checked_add(1) != Some(*next)
                    || matches!(
                        continuation.as_ref(),
                        ExpressionContinuation::Times { denominator, .. } if *denominator <= 0
                    )
                {
                    return Err(SnapshotError::Malformed("pending expression"));
                }
                validate_pending_values_continuation(
                    continuation,
                    expressions,
                    values,
                    snapshot,
                    program,
                    for_steps,
                )?;
                if let ExpressionContinuation::CallDefault {
                    entry, jobs, next, ..
                } = continuation.as_ref()
                {
                    let Some(function) = program
                        .functions
                        .iter()
                        .find(|function| function.entry == *entry && function.callable)
                    else {
                        return Err(SnapshotError::Malformed("pending call default"));
                    };
                    if *next == 0
                        || *next > jobs.len()
                        || jobs.len() > function.parameters.len()
                        || jobs.iter().any(|job| {
                            program
                                .variable_layouts
                                .get(job.target.variable as usize)
                                .is_none()
                        })
                    {
                        return Err(SnapshotError::Malformed("pending call default"));
                    }
                }
                if let ExpressionContinuation::Call {
                    function,
                    jobs,
                    prepared,
                    ..
                } = continuation.as_ref()
                {
                    let Some(target) = program.function(*function) else {
                        return Err(SnapshotError::Malformed("pending call"));
                    };
                    if !target.callable
                        || (target.event
                            && !program.project_config.runtime_flag("CompatiCallEvent"))
                        || prepared.len() != target.parameters.len()
                        || jobs.len() > prepared.len()
                        || jobs.iter().any(|job| job.index >= prepared.len())
                    {
                        return Err(SnapshotError::Malformed("pending call"));
                    }
                    let mut indices = HashSet::with_capacity(jobs.len());
                    if jobs.iter().any(|job| !indices.insert(job.index)) {
                        return Err(SnapshotError::Malformed("pending call"));
                    }
                }
                if let ExpressionContinuation::CharacterVarSet {
                    variable,
                    has_start,
                    has_end,
                    has_value,
                } = continuation.as_ref()
                {
                    let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                        return Err(SnapshotError::Malformed("pending expression"));
                    };
                    if !layout.character
                        || layout.constant
                        || layout.computed != ComputedVariable::None
                        || layout.dimensions.len() > 1
                        || expressions.len()
                            != 1 + usize::from(*has_start)
                                + usize::from(*has_end)
                                + usize::from(*has_value)
                    {
                        return Err(SnapshotError::Malformed("pending expression"));
                    }
                }
                match continuation.as_ref() {
                    ExpressionContinuation::UpdateTarget { variable, .. }
                    | ExpressionContinuation::SetManyValues {
                        target: brera_core::VariableTarget { variable, .. },
                    } => {
                        if program.variable_layouts.get(*variable as usize).is_none() {
                            return Err(SnapshotError::Malformed("pending expression"));
                        }
                    }
                    ExpressionContinuation::UpdateApply {
                        variable, value, ..
                    } => {
                        let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                            return Err(SnapshotError::Malformed("pending expression"));
                        };
                        if !value_matches_layout(value, layout) {
                            return Err(SnapshotError::Malformed("pending expression"));
                        }
                    }
                    ExpressionContinuation::SetManyApply { variable, values } => {
                        let Some(layout) = program.variable_layouts.get(*variable as usize) else {
                            return Err(SnapshotError::Malformed("pending expression"));
                        };
                        if values
                            .iter()
                            .any(|value| !value_matches_layout(value, layout))
                        {
                            return Err(SnapshotError::Malformed("pending expression"));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_statement_graphics_state(
    state: &GraphicsStatementState,
    guard: bool,
) -> Result<(), SnapshotError> {
    let matrix_count = state.matrix.map_or(0, |(_, count)| count);
    if state.arguments.is_empty()
        || state.argument_count == 0
        || state.argument_count.checked_add(matrix_count) != Some(state.arguments.len())
        || state.next == 0
        || state.next > state.arguments.len()
        || state.values.len() > state.arguments.len()
    {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    if guard {
        if !state.guarded || state.next >= state.arguments.len() || state.values.len() != state.next
        {
            return Err(SnapshotError::Malformed("pending expression"));
        }
    } else if state.values.len().checked_add(1) != Some(state.next) {
        return Err(SnapshotError::Malformed("pending expression"));
    }
    Ok(())
}

fn value_matches_layout(value: &Value, layout: &brera_core::VariableLayout) -> bool {
    matches!(
        (value, layout.value_type),
        (Value::Int(_), ValueType::Integer) | (Value::Text(_), ValueType::String)
    )
}

fn value_type_name(value: &Value) -> &'static str {
    match value {
        Value::Int(_) => "integer",
        Value::Text(_) => "string",
        Value::Empty => "empty",
    }
}

fn layout_value_type_name(layout: &brera_core::VariableLayout) -> &'static str {
    match layout.value_type {
        ValueType::Integer => "integer",
        ValueType::String => "string",
    }
}

fn sparse_indices_in_bounds(
    indices: &[i64],
    layout: &brera_core::VariableLayout,
    character_count: u32,
) -> bool {
    let indices = if layout.character {
        let Some((&character, indices)) = indices.split_first() else {
            return false;
        };
        if character < 0 || character >= i64::from(character_count) {
            return false;
        }
        indices
    } else {
        indices
    };
    indices.len() == layout.dimensions.len()
        && indices
            .iter()
            .zip(&layout.dimensions)
            .all(|(&index, &length)| index >= 0 && index < i64::from(length))
}

fn validate_snapshot_variables(
    snapshot: &VmSnapshot,
    program: &Program,
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    for (variable, (value, layout)) in snapshot
        .variables
        .iter()
        .zip(&program.variable_layouts)
        .enumerate()
    {
        let uninitialized_for_step =
            matches!(value, Value::Empty) && for_steps.contains(&(variable as VariableId));
        if !uninitialized_for_step && !value_matches_layout(value, layout) {
            return Err(SnapshotError::ScalarVariableLayout {
                variable: program.variables[variable].clone(),
                expected: layout_value_type_name(layout),
                actual: value_type_name(value),
            });
        }
    }

    let mut seen = HashSet::with_capacity(snapshot.indexed_variables.len());
    for entry in &snapshot.indexed_variables {
        let Some(layout) = program.variable_layouts.get(entry.variable as usize) else {
            return Err(SnapshotError::Malformed("indexed variable"));
        };
        if layout.reference
            || layout.forbidden
            || layout.computed != ComputedVariable::None
            || snapshot
                .dense_variables
                .get(entry.variable as usize)
                .is_some_and(Option::is_some)
            || !value_matches_layout(&entry.value, layout)
            || (entry.value == default_value(layout)
                && !snapshot
                    .sparse_defaults
                    .iter()
                    .any(|default| sparse_default_covers(default, entry, layout)))
            || !seen.insert((entry.variable, entry.indices.clone()))
        {
            return Err(SnapshotError::Malformed("indexed variable"));
        }

        if !sparse_indices_in_bounds(&entry.indices, layout, snapshot.character_count) {
            return Err(SnapshotError::Malformed("indexed variable layout"));
        }
    }
    let mut defaults = HashSet::with_capacity(snapshot.sparse_defaults.len());
    for entry in &snapshot.sparse_defaults {
        let Some(layout) = program.variable_layouts.get(entry.variable as usize) else {
            return Err(SnapshotError::Malformed("sparse default"));
        };
        let valid_prefix = if layout.character {
            entry.indices.len() == 1
                && entry.indices[0] >= 0
                && entry.indices[0] < i64::from(snapshot.character_count)
        } else {
            entry.indices.is_empty()
        };
        if layout.reference
            || layout.forbidden
            || layout.computed != ComputedVariable::None
            || layout.dimensions.is_empty()
            || entry.dimensions.is_empty()
            || entry.dimensions.len() != layout.dimensions.len()
            || entry
                .dimensions
                .iter()
                .zip(&layout.dimensions)
                .any(|(saved, current)| *saved == 0 || *saved > *current)
            || !valid_prefix
            || !value_matches_layout(&entry.value, layout)
            || !defaults.insert((
                entry.variable,
                entry.indices.clone(),
                entry.dimensions.clone(),
            ))
        {
            return Err(SnapshotError::Malformed("sparse default"));
        }
    }
    Ok(())
}

fn sparse_default_covers(
    default: &SparseDefault,
    entry: &IndexedValue,
    layout: &brera_core::VariableLayout,
) -> bool {
    let prefix_matches = if layout.character {
        default.indices.len() == 1
            && default.indices[0] == entry.indices.first().copied().unwrap_or(-1)
    } else {
        default.indices.is_empty()
    };
    let Some(element_indices) = entry.indices.get(usize::from(layout.character)..) else {
        return false;
    };
    default.variable == entry.variable
        && prefix_matches
        && default.dimensions.len() == layout.dimensions.len()
        && element_indices
            .iter()
            .zip(&default.dimensions)
            .all(|(index, dimension)| *index >= 0 && *index < i64::from(*dimension))
}

fn validate_temporary_states(
    snapshot: &VmSnapshot,
    program: &Program,
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    let pending =
        pending_frame_initializer_continuations(&snapshot.pending_expressions).collect::<Vec<_>>();
    let has_states = snapshot
        .call_stack
        .iter()
        .any(|frame| !frame.temporary_state.is_empty())
        || pending
            .iter()
            .any(|(call, _)| !pending_temporary_state(call).is_empty());
    let owners = if has_states {
        program
            .functions
            .iter()
            .flat_map(|function| {
                function
                    .temporary_variables
                    .iter()
                    .map(move |variable| (*variable, function.id))
            })
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };
    let storages = HashMap::new();
    let validate = |states: &[FrameVariableState],
                    active: &HashSet<u32>|
     -> Result<(), SnapshotError> {
        let mut seen = HashSet::new();
        let mut counts = HashMap::<u32, usize>::new();
        for state in states {
            let owner = *owners
                .get(&state.variable)
                .ok_or(SnapshotError::Malformed("temporary frame state"))?;
            if !active.contains(&owner) || !seen.insert(state.variable) {
                return Err(SnapshotError::Malformed("temporary frame state"));
            }
            validate_frame_variable_state(snapshot, program, state, &storages, false, for_steps)?;
            *counts.entry(owner).or_default() += 1;
        }
        for (owner, count) in counts {
            if program
                .function(owner)
                .is_none_or(|function| function.temporary_variables.len() != count)
            {
                return Err(SnapshotError::Malformed("temporary frame state"));
            }
        }
        Ok(())
    };
    let require_captured = |function: u32,
                            states: &[FrameVariableState],
                            previous: &[FrameVariableState]|
     -> Result<(), SnapshotError> {
        if let Some(owner) = program.function(function)
            && owner.temporary_variables.iter().any(|id| {
                !states
                    .iter()
                    .chain(previous)
                    .any(|state| state.variable == *id)
            })
        {
            return Err(SnapshotError::Malformed(
                "missing recursive temporary frame state",
            ));
        }
        Ok(())
    };
    let mut active = HashSet::new();
    for (index, frame) in snapshot.call_stack.iter().enumerate() {
        if let Some(function) = frame.function {
            active.insert(function);
        }
        validate(&frame.temporary_state, &active)?;
        let callee = snapshot
            .call_stack
            .get(index + 1)
            .and_then(|next| next.function)
            .or_else(|| {
                (index + 1 == snapshot.call_stack.len())
                    .then_some(snapshot.current_function)
                    .flatten()
            });
        if let Some(callee) = callee
            && active.contains(&callee)
        {
            require_captured(callee, &frame.temporary_state, &[])?;
        }
    }
    if let Some(function) = snapshot.current_function {
        active.insert(function);
    }
    for (call, _) in pending {
        let (function, tail, caller) = match call {
            FrameInitializationCall::Statement { function, tail, .. } => {
                (Some(*function), *tail, None)
            }
            FrameInitializationCall::Expression { function, .. } => (Some(*function), false, None),
            FrameInitializationCall::Dispatch {
                function,
                caller_function,
                ..
            } => (Some(*function), false, *caller_function),
            FrameInitializationCall::Startup { .. } => (None, false, None),
        };
        let mut pending_active = active.clone();
        if let Some(caller) = caller {
            pending_active.insert(caller);
        }
        let states = pending_temporary_state(call);
        validate(states, &pending_active)?;
        if let Some(function) = function {
            let reentered = pending_active.contains(&function)
                && (!tail
                    || snapshot
                        .call_stack
                        .iter()
                        .any(|frame| frame.function == Some(function)));
            if reentered {
                let previous = if tail {
                    snapshot
                        .call_stack
                        .last()
                        .map_or(&[][..], |frame| frame.temporary_state.as_slice())
                } else {
                    &[]
                };
                require_captured(function, states, previous)?;
            }
            if states
                .iter()
                .any(|state| owners.get(&state.variable) != Some(&function))
            {
                return Err(SnapshotError::Malformed("pending temporary frame state"));
            }
        }
    }
    Ok(())
}

fn validate_frame_state(
    snapshot: &VmSnapshot,
    program: &Program,
    frame_global_variables: &[VariableId],
    function_frame_variables: &[Vec<VariableId>],
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    let storages = snapshot
        .reference_storages
        .iter()
        .map(|storage| (storage.id, &storage.state))
        .collect::<HashMap<_, _>>();
    let frame_variables = OnceLock::<HashSet<VariableId>>::new();
    for frame in &snapshot.call_stack {
        if frame.dispatch_remaining.iter().any(|function| {
            *function != DISPATCH_STAGE
                && program
                    .function(*function)
                    .is_none_or(|function| !function.callable)
        }) {
            return Err(SnapshotError::Malformed("call frame dispatch"));
        }
        let mut tail_sources = HashSet::with_capacity(frame.tail_reference_sources.len());
        if frame.tail_reference_sources.iter().any(|variable| {
            !tail_sources.insert(*variable)
                || program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_none_or(|layout| layout.character)
                || !frame_variables
                    .get_or_init(|| function_frame_variables.iter().flatten().copied().collect())
                    .contains(variable)
        }) {
            return Err(SnapshotError::Malformed("call frame tail references"));
        }
        if frame.function.is_none() && frame.frame_state.is_empty() {
            continue;
        }
        let allowed = frame
            .function
            .and_then(|function| function_frame_variables.get(function as usize))
            .map(Vec::as_slice)
            .unwrap_or(frame_global_variables);
        if frame.frame_state.len() != allowed.len() {
            return Err(SnapshotError::Malformed("call frame variables"));
        }
        let mut remaining = allowed.iter().copied().collect::<HashSet<_>>();
        if remaining.len() != frame.frame_state.len() {
            return Err(SnapshotError::Malformed("call frame variables"));
        }
        for state in &frame.frame_state {
            if !remaining.remove(&state.variable) {
                return Err(SnapshotError::Malformed("call frame variables"));
            }
            validate_frame_variable_state(snapshot, program, state, &storages, false, for_steps)?;
        }
    }
    Ok(())
}

fn validate_frame_variable_state(
    snapshot: &VmSnapshot,
    program: &Program,
    state: &FrameVariableState,
    storages: &HashMap<u64, &FrameVariableState>,
    detached: bool,
    for_steps: &HashSet<VariableId>,
) -> Result<(), SnapshotError> {
    let Some(layout) = program.variable_layouts.get(state.variable as usize) else {
        return Err(SnapshotError::Malformed("call frame variable layout"));
    };
    let uninitialized_for_step =
        matches!(state.scalar, Value::Empty) && for_steps.contains(&state.variable);
    if (!uninitialized_for_step && !value_matches_layout(&state.scalar, layout))
        || state.storage.is_some_and(|id| {
            !layout.dynamic
                || layout.reference
                || state.reference_storage.is_some()
                || storages
                    .get(&id)
                    .is_none_or(|storage| storage.variable != state.variable)
        })
        || state.reference_storage.is_some_and(|id| {
            state.reference.is_none()
                || storages.get(&id).is_none_or(|storage| {
                    !reference_binding_valid(program, state.variable, storage.variable)
                })
        })
        || state.reference.is_some() && !layout.reference
        || state.reference.is_some_and(|target| {
            target as usize >= program.variables.len()
                || state.reference_storage.is_none()
                    && !reference_binding_valid(program, state.variable, target)
        })
    {
        return Err(SnapshotError::Malformed("call frame variable layout"));
    }
    if let Some(values) = &state.dense {
        if !detached
            && snapshot
                .dense_variables
                .get(state.variable as usize)
                .is_none_or(Option::is_none)
        {
            return Err(SnapshotError::Malformed("call frame dense variable"));
        }
        let expected = layout
            .dimensions
            .iter()
            .try_fold(1_usize, |size, dimension| {
                size.checked_mul(*dimension as usize)
            });
        if !layout.dynamic && expected != Some(values.len())
            || values
                .iter()
                .any(|value| !value_matches_layout(value, layout))
        {
            return Err(SnapshotError::Malformed("call frame dense variable"));
        }
        let (Some(dirty), Some(indices)) = (&state.dense_dirty, &state.dense_dirty_indices) else {
            return Err(SnapshotError::Malformed("call frame dirty metadata"));
        };
        let mut unique = HashSet::with_capacity(indices.len());
        if dirty.len() != values.len()
            || indices
                .iter()
                .any(|index| *index >= dirty.len() || !unique.insert(*index))
            || dirty
                .iter()
                .enumerate()
                .any(|(index, flag)| *flag != unique.contains(&index))
        {
            return Err(SnapshotError::Malformed("call frame dirty metadata"));
        }
    } else if state.dense_dirty.is_some() || state.dense_dirty_indices.is_some() {
        return Err(SnapshotError::Malformed("call frame dirty metadata"));
    }
    let mut sparse_keys = HashSet::with_capacity(state.sparse.len());
    if state.dense.is_some() && !state.sparse.is_empty()
        || layout.dimensions.is_empty() && !state.sparse.is_empty()
        || state.sparse.iter().any(|(indices, value)| {
            !sparse_indices_in_bounds(indices, layout, snapshot.character_count)
                || !value_matches_layout(value, layout)
                || !sparse_keys.insert(indices)
        })
    {
        return Err(SnapshotError::Malformed("call frame sparse variable"));
    }
    let mut default_keys = HashSet::with_capacity(state.sparse_defaults.len());
    if (!state.sparse_defaults.is_empty() && layout.dimensions.is_empty())
        || state
            .sparse_defaults
            .iter()
            .any(|(indices, dimensions, value)| {
                let valid_prefix = if layout.character {
                    indices.len() == 1
                        && indices[0] >= 0
                        && indices[0] < i64::from(snapshot.character_count)
                } else {
                    indices.is_empty()
                };
                !valid_prefix
                    || dimensions.is_empty()
                    || dimensions.len() != layout.dimensions.len()
                    || dimensions
                        .iter()
                        .zip(&layout.dimensions)
                        .any(|(saved, current)| *saved == 0 || *saved > *current)
                    || !value_matches_layout(value, layout)
                    || !default_keys.insert((indices, dimensions))
            })
    {
        return Err(SnapshotError::Malformed("call frame sparse default"));
    }
    Ok(())
}

fn retain_sparse_variables(values: &mut SparseVariables, targets: &[bool]) {
    if !targets.contains(&true) {
        return;
    }
    values.retain_variables(|variable| !targets.get(variable as usize).copied().unwrap_or(false));
}

#[cfg(test)]
mod sparse_reset_tests {
    use super::*;

    #[test]
    fn removes_all_target_variables_in_one_pass() {
        let mut values = SparseVariables::from([
            ((0, vec![0]), Value::Int(10)),
            ((1, vec![0]), Value::Int(20)),
            ((1, vec![1]), Value::Int(21)),
            ((2, vec![0]), Value::Int(30)),
            ((9, vec![0]), Value::Int(90)),
        ]);

        retain_sparse_variables(&mut values, &[false, true, false]);

        assert_eq!(values.len(), 3);
        assert_eq!(values.get(0, &[0]), Some(&Value::Int(10)));
        assert_eq!(values.get(2, &[0]), Some(&Value::Int(30)));
        assert_eq!(values.get(9, &[0]), Some(&Value::Int(90)));
    }
}

#[cfg(test)]
mod receiver_budget_tests {
    use super::*;

    #[test]
    fn retired_budget_omits_unstored_names() {
        let name = EraString::from("table");
        let mut maps = StringMaps::new();
        let mut current_map = StringMap::new();
        current_map.insert(EraString::from("key"), EraString::from("value"));
        maps.insert(name.clone(), current_map);
        let replacement = StringMap::new();
        let (_, map_bytes) = map_snapshot_budget_after_replace_with_retired(
            &maps,
            &IndexMap::new(),
            &name,
            &replacement,
            true,
        )
        .expect("map budget");
        assert_eq!(
            map_bytes,
            string_maps_snapshot_bytes(&maps).expect("current map bytes")
        );

        let mut tables = DataTables::new();
        tables.insert(name.clone(), DataTable::new());
        let mut retired = IndexMap::new();
        retired.insert(7, DataTable::new());
        let replacement = DataTable::new();
        let (_, _, _, table_bytes) = data_table_snapshot_budget_after_replace_with_retired(
            &tables,
            &retired,
            &name,
            &replacement,
            true,
        )
        .expect("table budget");
        let expected = tables[&name]
            .allocation_bytes()
            .expect("current table bytes")
            .checked_add(retired[&7].allocation_bytes().expect("retired table bytes"))
            .and_then(|bytes| bytes.checked_add(name.utf16_len() * 2))
            .and_then(|bytes| {
                bytes.checked_add(
                    replacement
                        .allocation_bytes()
                        .expect("replacement table bytes"),
                )
            })
            .expect("expected table bytes");
        assert_eq!(table_bytes, expected);
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum HotReloadError {
    #[error("hot reload requires a stable input wait or halted VM")]
    Unstable,
    #[error("hot reload program layout is incompatible")]
    Layout(Vec<ProgramLayoutIssue>),
    #[error("hot reload cannot map the {kind} program counter in function {function}")]
    ProgramCounter { kind: &'static str, function: u32 },
    #[error("hot reload snapshot migration failed: {0}")]
    Snapshot(#[from] SnapshotError),
}

fn save_layout(layout: &brera_core::VariableLayout, character: bool) -> bool {
    (if character {
        layout.character && layout.save_data
    } else {
        layout.save_data && !layout.character
    }) && !layout.forbidden
        && !layout.constant
        && !layout.global
        && !layout.reference
        && !layout.dynamic
        && layout.computed == ComputedVariable::None
}

fn character_transfer_layout(layout: &brera_core::VariableLayout) -> bool {
    layout.character
        && !layout.forbidden
        && !layout.constant
        && !layout.global
        && !layout.reference
        && !layout.dynamic
        && layout.computed == ComputedVariable::None
}

fn global_layout(layout: &brera_core::VariableLayout) -> bool {
    layout.global
        && !layout.constant
        && !layout.reference
        && !layout.character
        && !layout.dynamic
        && !layout.forbidden
        && layout.computed == ComputedVariable::None
}

#[derive(Clone, Copy)]
pub(in crate::vm) enum ExtendedSaveScope {
    Slot,
    Global,
}

fn global_save_layout(layout: &brera_core::VariableLayout) -> bool {
    global_layout(layout) && layout.save_data
}

fn empty_save_payload(
    layout: &brera_core::VariableLayout,
    default: Value,
    ranges: Vec<(Vec<u32>, Value)>,
) -> SavePayload {
    match (layout.value_type, layout.dimensions.is_empty()) {
        (ValueType::Integer, true) => SavePayload::Int(default.as_int()),
        (ValueType::String, true) => SavePayload::String(default.as_era_string()),
        (ValueType::Integer, false) => SavePayload::SparseIntArray {
            dimensions: layout.dimensions.clone(),
            default: default.as_int(),
            default_ranges: ranges
                .iter()
                .map(|(dimensions, value)| SparseIntDefaultRange {
                    dimensions: dimensions.clone(),
                    value: value.as_int(),
                })
                .collect(),
            values: Vec::new(),
        },
        (ValueType::String, false) => SavePayload::SparseStringArray {
            dimensions: layout.dimensions.clone(),
            default: default.as_era_string(),
            default_ranges: ranges
                .iter()
                .map(|(dimensions, value)| SparseStringDefaultRange {
                    dimensions: dimensions.clone(),
                    value: value.as_era_string(),
                })
                .collect(),
            values: Vec::new(),
        },
    }
}

fn set_save_payload(payload: &mut SavePayload, index: usize, value: &Value) {
    match payload {
        SavePayload::Int(slot) if index == 0 => *slot = value.as_int(),
        SavePayload::String(slot) if index == 0 => *slot = value.as_era_string(),
        SavePayload::IntArray { values, .. } => {
            if let Some(slot) = values.get_mut(index) {
                *slot = value.as_int();
            }
        }
        SavePayload::StringArray { values, .. } => {
            if let Some(slot) = values.get_mut(index) {
                *slot = value.as_era_string();
            }
        }
        SavePayload::SparseIntArray {
            dimensions,
            default,
            default_ranges,
            values,
        } => {
            let value = value.as_int();
            let indices = unflatten_index(dimensions, index).unwrap_or_default();
            let baseline = default_ranges
                .iter()
                .rev()
                .find(|range| {
                    indices
                        .iter()
                        .zip(&range.dimensions)
                        .all(|(index, extent)| *index < i64::from(*extent))
                })
                .map_or(*default, |range| range.value);
            if value == baseline {
                return;
            }
            values.push((index as u32, value));
        }
        SavePayload::SparseStringArray {
            dimensions,
            default,
            default_ranges,
            values,
        } => {
            let value = value.as_era_string();
            let indices = unflatten_index(dimensions, index).unwrap_or_default();
            let baseline = default_ranges
                .iter()
                .rev()
                .find(|range| {
                    indices
                        .iter()
                        .zip(&range.dimensions)
                        .all(|(index, extent)| *index < i64::from(*extent))
                })
                .map_or(&*default, |range| &range.value);
            if &value == baseline {
                return;
            }
            values.push((index as u32, value));
        }
        _ => {}
    }
}

pub(in crate::vm) struct LoadDocumentState {
    animation_interval_ms: u16,
    flow_input: FlowInputState,
    hotkey_state: Option<Vec<i64>>,
    output: OutputSnapshot,
    line_count: i64,
    variables: Vec<Value>,
    dense_variables: Vec<Option<Vec<Value>>>,
    dense_dirty: Vec<Option<Vec<bool>>>,
    dense_dirty_indices: Vec<Option<Vec<usize>>>,
    indexed_variables: SparseVariables,
    sparse_defaults: SparseDefaults,
    sparse_variable_ids: foldhash::HashSet<VariableId>,
    reference_storages: HashMap<u64, LiveReferenceStorage>,
    reference_storage_bindings: HashMap<VariableId, u64>,
    next_reference_storage: u64,
    array_find_cache: foldhash::HashMap<VariableId, CachedSearches>,
    array_find_cache_entries: usize,
    array_find_cache_bytes: usize,
    character_count: u32,
    string_maps: StringMaps,
    string_map_generations: IndexMap<EraString, u64>,
    string_map_next_generation: u64,
    retired_string_maps: IndexMap<u64, StringMap>,
    xml_documents: XmlDocuments,
    xml_document_ids: XmlDocumentIds,
    xml_document_next_id: u64,
    xml_retired_documents: XmlRetiredDocuments,
    xml_arenas: BTreeMap<u64, XmlArena>,
    xml_live_arenas: HashSet<u64>,
    data_tables: DataTables,
    data_table_generations: IndexMap<EraString, u64>,
    data_table_next_generation: u64,
    retired_data_tables: IndexMap<u64, DataTable>,
    data_table_row_captures: BTreeMap<u64, DataTableRowCapture>,
    next_data_table_row_capture: u64,

    translation_memory: TranslationMemoryState,
    data_table_query_cache: HashMap<
        (brera_core::EraString, String, String),
        crate::data_table_query::DataTableQueryPlan,
    >,
    rng: Sfmt19937,
    approximations: Vec<ApproximationEvent>,
    executed_functions: Vec<bool>,
    executed_builtins: Vec<bool>,
    host_wait: Option<HostWait>,
    pending_sprite_generation: Option<u64>,
    host_generation: u64,
    host_generation_projection: Option<GenerationProjection>,
    dynamic_variables: Interner,
    dynamic_strings: Interner,
    dynamic_targets: HashMap<Option<u32>, HashMap<String, Arc<VariableTarget>>>,
    dynamic_target_count: usize,
    dynamic_target_candidates: Vec<Option<u64>>,
    dynamic_expressions: HashMap<(Option<u32>, String), ExprCode>,
    dynamic_forms: HashMap<(Option<u32>, String), ExprCode>,
    dynamic_function_ids: NameMap<String, Option<u32>>,
    dynamic_function_cache_bytes: usize,
    regex_cache: HashMap<String, CompiledRegex>,
}

impl LoadDocumentState {
    pub(in crate::vm) fn capture(vm: &mut Vm, reset_data: bool) -> Self {
        let mut dense_variables = Vec::with_capacity(vm.data.dense_variables.len());
        let mut dense_dirty = Vec::with_capacity(vm.data.dense_dirty.len());
        let mut dense_dirty_indices = Vec::with_capacity(vm.data.dense_dirty_indices.len());
        for (variable, layout) in vm.program.variable_layouts.iter().enumerate() {
            // Resettable arrays use lazy defaults while their buffers back rollback.
            let discard = reset_data
                && Vm::resets_data_layout(layout)
                && !vm
                    .metadata
                    .temporary_variables
                    .contains(&(variable as VariableId))
                && vm.data.frame_dense_lengths[variable].is_some()
                && (layout.value_type != ValueType::String || layout.initial_values.is_empty());
            if discard {
                dense_variables.push(vm.data.dense_variables[variable].take());
                dense_dirty.push(vm.data.dense_dirty[variable].take());
                dense_dirty_indices.push(vm.data.dense_dirty_indices[variable].take());
            } else {
                dense_variables.push(vm.data.dense_variables[variable].clone());
                dense_dirty.push(vm.data.dense_dirty[variable].clone());
                dense_dirty_indices.push(vm.data.dense_dirty_indices[variable].clone());
            }
        }
        Self {
            animation_interval_ms: vm.animation_interval_ms,
            flow_input: vm.flow_input.clone(),
            hotkey_state: vm.hotkey_state.clone(),
            output: vm.output.snapshot(),
            line_count: vm.line_count,
            variables: vm.data.variables.clone(),
            dense_variables,
            dense_dirty,
            dense_dirty_indices,
            indexed_variables: vm.data.indexed_variables.clone(),
            sparse_defaults: vm.data.sparse_defaults.clone(),
            sparse_variable_ids: vm.data.sparse_variable_ids.clone(),
            reference_storages: vm.data.reference_storages.clone(),
            reference_storage_bindings: vm.data.reference_storage_bindings.clone(),
            next_reference_storage: vm.data.next_reference_storage,
            array_find_cache: vm.array_find_cache.clone(),
            array_find_cache_entries: vm.array_find_cache_entries,
            array_find_cache_bytes: vm.array_find_cache_bytes,
            character_count: vm.data.character_count,
            string_maps: vm.data.string_maps.clone(),
            string_map_generations: vm.data.string_map_generations.clone(),
            string_map_next_generation: vm.data.string_map_next_generation,
            retired_string_maps: vm.data.retired_string_maps.clone(),
            xml_documents: vm.data.xml_documents.clone(),
            xml_document_ids: vm.data.xml_document_ids.clone(),
            xml_document_next_id: vm.data.xml_document_next_id,
            xml_retired_documents: vm.data.xml_retired_documents.clone(),
            xml_arenas: vm.data.xml_arenas.clone(),
            xml_live_arenas: vm.xml_live_arenas.clone(),
            data_tables: vm.data.data_tables.clone(),
            data_table_generations: vm.data.data_table_generations.clone(),
            data_table_next_generation: vm.data.data_table_next_generation,
            retired_data_tables: vm.data.retired_data_tables.clone(),
            data_table_row_captures: vm.data_table_row_captures.clone(),
            next_data_table_row_capture: vm.next_data_table_row_capture,

            translation_memory: vm.data.translation_memory.clone(),
            data_table_query_cache: vm.data_table_query_cache.clone(),
            rng: vm.data.rng.clone(),
            approximations: vm.approximations.clone(),
            executed_functions: vm.executed_functions.clone(),
            executed_builtins: vm.executed_builtins.clone(),
            host_wait: vm.host_wait.clone(),
            pending_sprite_generation: vm.pending_sprite_generation,
            host_generation: vm.host_generation,
            host_generation_projection: vm.host_generation_projection,
            dynamic_variables: vm.dynamic_variables.clone(),
            dynamic_strings: vm.dynamic_strings.clone(),
            dynamic_targets: vm.dynamic_targets.clone(),
            dynamic_target_count: vm.dynamic_target_count,
            dynamic_target_candidates: vm.dynamic_target_candidates.clone(),
            dynamic_expressions: vm.dynamic_expressions.clone(),
            dynamic_forms: vm.dynamic_forms.clone(),
            dynamic_function_ids: vm.dynamic_function_ids.clone(),
            dynamic_function_cache_bytes: vm.dynamic_function_cache_bytes,
            regex_cache: vm.regex_cache.clone(),
        }
    }

    pub(in crate::vm) fn restore(self, vm: &mut Vm) {
        vm.animation_interval_ms = self.animation_interval_ms;
        vm.flow_input = self.flow_input;
        vm.hotkey_state = self.hotkey_state;
        vm.output = OutputTransaction::restore(self.output);
        vm.line_count = self.line_count;
        vm.map_allocation = None;
        vm.xml_query_cache.clear();
        vm.data.variables = self.variables;
        vm.data.dense_variables = self.dense_variables;
        vm.data.dense_dirty = self.dense_dirty;
        vm.data.dense_dirty_indices = self.dense_dirty_indices;
        vm.data.indexed_variables = self.indexed_variables;
        vm.data.sparse_defaults = self.sparse_defaults;
        vm.data.sparse_variable_ids = self.sparse_variable_ids;
        vm.data.reference_storages = self.reference_storages;
        vm.data.reference_storage_bindings = self.reference_storage_bindings;
        vm.data.next_reference_storage = self.next_reference_storage;
        vm.array_find_cache = self.array_find_cache;
        vm.array_find_cache_entries = self.array_find_cache_entries;
        vm.array_find_cache_bytes = self.array_find_cache_bytes;
        vm.data.character_count = self.character_count;
        vm.data.string_maps = self.string_maps;
        vm.data.string_map_generations = self.string_map_generations;
        vm.data.string_map_next_generation = self.string_map_next_generation;
        vm.data.retired_string_maps = self.retired_string_maps;
        vm.data.xml_documents = self.xml_documents;
        vm.data.xml_document_ids = self.xml_document_ids;
        vm.data.xml_document_next_id = self.xml_document_next_id;
        vm.data.xml_retired_documents = self.xml_retired_documents;
        vm.data.xml_arenas = self.xml_arenas;
        vm.xml_live_arenas = self.xml_live_arenas;
        vm.rebuild_xml_cleanup_pending();
        vm.data.data_tables = self.data_tables;
        vm.data_table_append_allocation = None;
        vm.data_table_append_allocation_lru.clear();
        vm.data_table_index_cache = None;
        vm.data_table_index_cache_lru.clear();
        vm.data_table_sibling_cache = None;
        vm.data.data_table_generations = self.data_table_generations;
        vm.data.data_table_next_generation = self.data_table_next_generation;
        vm.data.retired_data_tables = self.retired_data_tables;
        vm.data_table_row_captures = self.data_table_row_captures;
        vm.next_data_table_row_capture = self.next_data_table_row_capture;
        vm.data.translation_memory = self.translation_memory;
        vm.data_table_query_cache = self.data_table_query_cache;
        vm.data.rng = self.rng;
        vm.approximations = self.approximations;
        vm.executed_functions = self.executed_functions;
        vm.executed_builtins = self.executed_builtins;
        vm.host_wait = self.host_wait;
        vm.pending_sprite_generation = self.pending_sprite_generation;
        vm.host_generation = self.host_generation;
        vm.host_generation_projection = self.host_generation_projection;
        vm.dynamic_variables = self.dynamic_variables;
        vm.dynamic_strings = self.dynamic_strings;
        vm.dynamic_targets = self.dynamic_targets;
        vm.dynamic_target_count = self.dynamic_target_count;
        vm.dynamic_target_candidates = self.dynamic_target_candidates;
        vm.dynamic_expressions = self.dynamic_expressions;
        vm.dynamic_forms = self.dynamic_forms;
        vm.dynamic_function_ids = self.dynamic_function_ids;
        vm.dynamic_function_cache_bytes = self.dynamic_function_cache_bytes;
        vm.regex_cache = self.regex_cache;
    }
}
