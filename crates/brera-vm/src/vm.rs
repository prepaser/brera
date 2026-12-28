use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    num::NonZeroU16,
    ops::Index,
    sync::{Arc, Mutex, OnceLock},
};

use brera_core::{
    ArrayAggregateExpr, ArrayCountExpr, ArrayFindExpr, ArrayMultiSortExExpr, AudioCommand,
    BUILTINS, BackgroundImageCommand, BinaryOp, BitOperation, BuiltinColorMatrixExpr, BuiltinExpr,
    BuiltinSuspension, CharacterFindExpr, CharacterOperation, CompiledRegex, ComputedVariable,
    DISPATCH_STAGE, DataTableColumnNamesExpr, DataTableRowPairsExpr, DataTableRowRemoveExpr,
    DataTableRowWriteExpr, DataTableSelectExpr, DataTableToXmlExpr, DynamicMethodExpr,
    DynamicVarSetExpr, DynamicVariableExpr, DynamicVariableOperation, EnumerateFilesExpr,
    EnumerateNamesExpr, EraString, ExprCode, ExprCompiler, ExprOp, FormCompiler, FormatExpr,
    FunctionExpr, GetNumExpr, GraphicsCommand, HotkeyExpression, HotkeyInstruction, IndexedExpr,
    InitialValue, Instruction, Interner, MapGetKeysExpr, MutateExpr, NameMap, NameMatch,
    NameRegistry, Program, ReferenceSource, RegexMatchExpr, ReplaceError, ReplaceExpr,
    ResolvedIndexNames, Span, StatusPrint, StringJoinExpr, SystemPhase, TemporaryKind, TernaryExpr,
    TextBoxCommand, TooltipCommand, UnaryOp, ValueType, VariableId, VariableTarget, XmlAddExpr,
    XmlGetExpr, XmlRemoveExpr, XmlReplaceExpr, XmlSetExpr, builtin_id, replace_regex_dotnet,
    split_arguments,
};
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences, options::CollatorOptions};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use smallvec::SmallVec;

use reload_mapping::map_program_counter;

use crate::{
    HostRequest, HostResponse, InputKind, LegacySaveField, LegacySaveLayout, OutputOp,
    RuntimeFault, SaveDocument, SaveEntry, SaveError, SavePayload, Sfmt19937,
    SparseIntDefaultRange, SparseStringDefaultRange, Value, VmEvent, character_store,
    config::{RuntimeConfigValue, get as get_config},
    data_table::{DataKind, DataRow, DataTable, DataTableError, DataTables, DataValue},
    data_table_query::DataTableQueryError,
    data_table_xml::{from_xml as data_table_from_xml, to_xml as data_table_to_xml},
    input::{InputState, InputWait, MouseInput, PrimitiveInput},
    output::{OutputSnapshot, OutputTransaction},
    store::{
        SparseDefaults, SparseVariables, VariableStore, VariableStoreMut, advance_last_index,
        checked_array_range, clamped_array_range, copy_array_intersection, flatten_index,
        normalized_multi_indices, reorder_array_rows, unflatten_index,
    },
    string_map::{
        MapXmlError, StringMap, StringMaps, parse_entries as parse_map_xml_entries, to_xml,
    },
    text::{
        convert_kana_era, create_bar, decode_text_file, encode_text_file, encoded_length,
        encoded_substring, split_print_c_buttons_era, string_find, utf16_substring,
    },
    xml_arena::{XmlArena, XmlNodeId},
    xml_document::{
        XmlDocumentError, XmlDocumentIds, XmlDocuments, XmlRetiredDocuments,
        validate_document_allow_empty,
    },
    xml_mutation::{XmlMutationError, normalize_document as normalize_xml_document},
    xml_query::XmlQueryError,
};

mod ablup;
mod builtin_eval;
mod character;
mod collection_builtin;
mod compatibility;
mod console;
mod continuation_state;
mod data_table_builtin;
mod debugger;
mod dynamic;
mod expression_continuation;
mod expression_eval;
mod expression_machine;
mod frame;
mod graphics_guard;
mod host_builtin;
mod host_contract;
mod host_path;
mod host_resume;
mod input;
mod inspection;
#[cfg(target_arch = "wasm32")]
mod jit;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "vm/jit/cost.rs"]
mod jit_cost;
mod persistence;
#[cfg(feature = "vm-profile")]
mod profile;
mod regex;
mod reload_mapping;
mod repl;
mod row_transfer;
mod scheduler;
mod shop;
mod state;
mod system;
mod task;
mod train;
mod translation_builtin;
mod variables;
mod xml_builtin;

pub use ablup::AblupTask;
pub use compatibility::ContinuationCompatibility;
pub use continuation_state::HostContinuation;
pub use debugger::{DebugBreakpoint, DebugBreakpointResolution, DebugCommand};
use expression_machine::{ExpressionCall, ExpressionProgress, ExpressionTranslation};
pub use expression_machine::{ExpressionContinuation, ExpressionMachine, PendingExpression};
use host_path::{
    data_file_name, enum_files_path, text_file_path, wildcard_match_ignore_ascii_case,
};
pub use persistence::{HotReloadError, SnapshotError};
pub use shop::ShopTask;
pub use state::{
    DefaultTitleStage, FlowInputState, HostInitialValue, HostWait, ReferenceStorage,
    ReferenceStorageBinding, RuntimePhase, RuntimeStringBase, SaveGameStage, SaveGameTask,
    SaveSlot, TooltipState, VmSnapshot,
};
use state::{
    MAX_TRANSLATION_ENTRY_BYTES, MAX_TRANSLATION_HISTORY, PendingBegin, RecentTranslation,
    TranslationMemoryState,
};
pub use task::{AsyncTask, AsyncTaskEvent};
pub use train::{TrainControl, TrainTask};

pub const SNAPSHOT_VERSION: u32 = 1;

#[derive(Clone, Copy)]
struct PrintOptions {
    plain: bool,
    newline: bool,
    column: Option<bool>,
    kana: bool,
    default_color: bool,
}
struct DynamicVariableRequest {
    operation: DynamicVariableOperation,
    source: String,
    target: Arc<VariableTarget>,
    raw: Vec<i64>,
    value: Option<ExprCode>,
}

pub(super) fn dynamic_name_string(value: &Value) -> Option<String> {
    match value {
        Value::Text(EraString::Utf16(units)) => String::from_utf16(units).ok(),
        _ => Some(value.as_string()),
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct DynamicVarSetInput {
    value: Option<ExprCode>,
    set_all_dimensions: Option<ExprCode>,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ArrayMultiSortExRequest {
    key: ExprCode,
    key_variable: Option<VariableId>,
    arrays: VariableId,
    fixed_length: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct StringJoinRequest {
    target: VariableTarget,
    variable: VariableId,
    dimensions: Vec<u32>,
    character: bool,
    length: i64,
    start: Option<ExprCode>,
    count: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ArrayAggregateRequest {
    operation: brera_core::ArrayAggregate,
    target: VariableTarget,
    variable: VariableId,
    dimensions: Vec<u32>,
    character: bool,
    across_characters: bool,
    length: i64,
    end: Option<ExprCode>,
}

struct ArrayAggregateInput {
    operation: brera_core::ArrayAggregate,
    target: VariableTarget,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    across_characters: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ArrayCountRequest {
    predicate: brera_core::ArrayPredicate,
    target: VariableTarget,
    variable: VariableId,
    value_type: ValueType,
    dimensions: Vec<u32>,
    character: bool,
    across_characters: bool,
    length: i64,
    value: ExprCode,
    upper: Option<ExprCode>,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    minimum: Option<i64>,
    maximum: Option<i64>,
}

struct ArrayCountInput {
    predicate: brera_core::ArrayPredicate,
    target: VariableTarget,
    value: ExprCode,
    upper: Option<ExprCode>,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    across_characters: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct CharacterFindRequest {
    target: VariableTarget,
    variable: VariableId,
    value_type: ValueType,
    dimensions: Vec<u32>,
    value: ExprCode,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    last: bool,
}

struct CharacterFindInput {
    target: VariableTarget,
    value: ExprCode,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    last: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ArrayFindRequest {
    target: VariableTarget,
    variable: VariableId,
    value_type: ValueType,
    dimensions: Vec<u32>,
    character: bool,
    length: i64,
    value: ExprCode,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    complete: Option<ExprCode>,
    last: bool,
}

type ArrayFindBounds = (i64, i64, bool);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct MapGetKeysRequest {
    output: Option<VariableTarget>,
    do_output: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct DataTableSelectRequest {
    filter: Option<ExprCode>,
    sort: Option<ExprCode>,
    output: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct DataTableRowWriteRequest {
    set: bool,
    id: Option<ExprCode>,
    columns: VariableId,
    values: VariableId,
    count: ExprCode,
}

struct DataTableRowWriteInput {
    set: bool,
    name: EraString,
    id: Option<i64>,
    reserved_id: Option<i64>,
    columns: VariableId,
    values: VariableId,
    count: i64,
    generation: Option<u64>,
    row_capture: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DataTableRowCapture {
    name: EraString,
    generation: u64,
    id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detached: Option<DataRow>,
}

enum DataTableRowWriteResult {
    Value(i64),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct DataTableRowPairsRequest {
    id: Option<ExprCode>,
    pairs: Vec<(ExprCode, Option<ExprCode>)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct DataTableRowPairsState {
    set: bool,
    name: EraString,
    generation: Option<u64>,
    id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row_capture: Option<u64>,
    pairs: Vec<(ExprCode, Option<ExprCode>)>,
    next: usize,
    values: Vec<(EraString, Option<DataValue>)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlGetRequest {
    by_name: bool,
    path: ExprCode,
    output_argument: Option<ExprCode>,
    output_variable: Option<VariableId>,
    output_style: Option<ExprCode>,
    #[serde(default)]
    source_identity: Option<XmlDocumentIdentity>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlSetRequest {
    by_name: bool,
    source_target: Option<VariableTarget>,
    source_location: Option<VariableLocation>,
    path: ExprCode,
    value: ExprCode,
    set_all: Option<ExprCode>,
    style: Option<ExprCode>,
    #[serde(default)]
    source_identity: Option<XmlDocumentIdentity>,
    selection: Option<XmlSelection>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlRemoveRequest {
    by_name: bool,
    attribute: bool,
    source_target: Option<VariableTarget>,
    source_location: Option<VariableLocation>,
    path: ExprCode,
    set_all: Option<ExprCode>,
    #[serde(default)]
    source_identity: Option<XmlDocumentIdentity>,
    #[serde(default)]
    selection: Option<XmlSelection>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlAddRequest {
    by_name: bool,
    attribute: bool,
    source_target: Option<VariableTarget>,
    source_location: Option<VariableLocation>,
    path: ExprCode,
    payload: ExprCode,
    attribute_value: Option<ExprCode>,
    method: Option<ExprCode>,
    set_all: Option<ExprCode>,
    #[serde(default)]
    source: Option<ExprCode>,
    #[serde(default)]
    source_identity: Option<XmlDocumentIdentity>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct XmlAddState {
    source: Option<Value>,
    path: String,
    payload: String,
    attribute_value: String,
    method: i64,
    #[serde(default)]
    set_all: bool,
    #[serde(default)]
    selection: Option<XmlSelection>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlReplaceRequest {
    by_name: bool,
    whole_document: bool,
    source_target: Option<VariableTarget>,
    source_location: Option<VariableLocation>,
    path: Option<ExprCode>,
    replacement: ExprCode,
    set_all: Option<ExprCode>,
    #[serde(default)]
    source: Option<ExprCode>,
    #[serde(default)]
    source_identity: Option<XmlDocumentIdentity>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
struct XmlReplaceState {
    source: Option<Value>,
    path: String,
    replacement: String,
    #[serde(default)]
    selection: Option<XmlSelection>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
struct XmlDocumentIdentity {
    name: EraString,
    id: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct XmlSelection {
    nodes: Vec<XmlNodeId>,
    suffix: String,
    guard_revision: Option<u64>,
    #[serde(default)]
    local_arena: Option<XmlArena>,
}

impl XmlSelection {
    fn retained_bytes(&self) -> Option<usize> {
        self.nodes
            .len()
            .checked_mul(std::mem::size_of::<XmlNodeId>())?
            .checked_add(self.suffix.len())?
            .checked_add(
                self.guard_revision
                    .map_or(0, |_| std::mem::size_of::<u64>()),
            )?
            .checked_add(
                self.local_arena
                    .as_ref()
                    .map_or(0, XmlArena::estimated_serialized_bytes),
            )
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct VariableLocation {
    variable: VariableId,
    indices: Vec<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
enum XmlMutationRequest {
    Set(XmlSetRequest),
    Remove(XmlRemoveRequest),
    Add(XmlAddRequest),
    Replace(XmlReplaceRequest),
}

impl XmlMutationRequest {
    fn by_name(&self) -> bool {
        match self {
            Self::Set(request) => request.by_name,
            Self::Remove(request) => request.by_name,
            Self::Add(request) => request.by_name,
            Self::Replace(request) => request.by_name,
        }
    }

    fn source_target(&self) -> Option<&VariableTarget> {
        match self {
            Self::Set(request) => request.source_target.as_ref(),
            Self::Remove(request) => request.source_target.as_ref(),
            Self::Add(request) => request.source_target.as_ref(),
            Self::Replace(request) => request.source_target.as_ref(),
        }
    }

    fn set_source_location(&mut self, location: VariableLocation) {
        match self {
            Self::Set(request) => request.source_location = Some(location),
            Self::Remove(request) => request.source_location = Some(location),
            Self::Add(request) => request.source_location = Some(location),
            Self::Replace(request) => request.source_location = Some(location),
        }
    }

    fn set_source_identity(&mut self, identity: Option<XmlDocumentIdentity>) {
        match self {
            Self::Set(request) => request.source_identity = identity,
            Self::Remove(request) => request.source_identity = identity,
            Self::Add(request) => request.source_identity = identity,
            Self::Replace(request) => request.source_identity = identity,
        }
    }

    fn source_identity(&self) -> Option<&XmlDocumentIdentity> {
        match self {
            Self::Set(request) => request.source_identity.as_ref(),
            Self::Remove(request) => request.source_identity.as_ref(),
            Self::Add(request) => request.source_identity.as_ref(),
            Self::Replace(request) => request.source_identity.as_ref(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ReplaceRequest {
    pattern: ExprCode,
    replacement: ExprCode,
    replacement_variable: Option<VariableId>,
    mode: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct RegexMatchRequest {
    pattern: ExprCode,
    output: Option<ExprCode>,
    group_count: Option<VariableTarget>,
    matches: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct RegexMatchResult {
    count: i64,
    group_length: i64,
    values: Vec<brera_core::EraString>,
    group_count: Option<VariableTarget>,
    matches: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct GraphicsStatementState {
    command: GraphicsCommand,
    argument_count: usize,
    arguments: Vec<ExprCode>,
    matrix: Option<(VariableId, usize)>,
    next: usize,
    values: Vec<Value>,
    guarded: bool,
    #[serde(default)]
    sprite_identity: Option<u64>,
    #[serde(default)]
    selected_sprite_identity: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ExpressionSink {
    Root,
    Push,
    Truthy,
    Falsy,
    BinaryRightFirst {
        operation: BinaryOp,
        right: Value,
    },
    DynamicVarSetApply {
        variable: VariableId,
        prefix: Vec<i64>,
        dimensions: Vec<u32>,
        value: Value,
        first: i64,
        last: i64,
        flat: usize,
        index: i64,
        set_all: bool,
    },
    BuiltinArgument {
        builtin: u32,
        arguments: Vec<ExprCode>,
        next: usize,
        values: Vec<Value>,
        #[serde(default)]
        order: BuiltinArgumentOrder,
        #[serde(default)]
        map_set_generation: Option<u64>,
        #[serde(default)]
        data_table_generation: Option<u64>,
        #[serde(default)]
        sprite_identity: Option<u64>,
        #[serde(default)]
        selected_sprite_identity: Option<u64>,
    },
    BuiltinGraphicsGuard {
        expression: ExprCode,
        sink: Box<ExpressionSink>,
        expect_created: Option<bool>,
        failure: i64,
    },
    StatementGraphicsArgument {
        state: GraphicsStatementState,
    },
    StatementGraphicsGuard {
        state: GraphicsStatementState,
        expect_created: Option<bool>,
        failure: i64,
    },
    StatementGraphicsResult,
    ReplaceSource {
        request: ReplaceRequest,
    },
    ReplaceMode {
        request: ReplaceRequest,
        source: brera_core::EraString,
    },
    ReplacePattern {
        request: ReplaceRequest,
        source: brera_core::EraString,
        mode: i64,
    },
    ReplaceReplacement {
        source: brera_core::EraString,
        pattern: brera_core::EraString,
        mode: i64,
    },
    BuiltinColorMatrix {
        builtin: u32,
        expressions: Vec<ExprCode>,
        argument_count: usize,
        matrix: VariableId,
        next: usize,
        values: Vec<Value>,
        #[serde(default)]
        sprite_identity: Option<u64>,
    },
    IndexedArgument {
        variable: VariableId,
        indices: Vec<ExprCode>,
        next: usize,
        values: Vec<i64>,
    },
    MutateIndex {
        target: VariableTarget,
        delta: i64,
        postfix: bool,
        next: usize,
        values: Vec<i64>,
    },
    FunctionArgument {
        function: u32,
        jobs: ExpressionArgumentJobs,
        next: usize,
        values: PreparedCallArguments,
    },
    GetNumKey {
        variable: VariableId,
        dimension: Option<ExprCode>,
    },
    GetNumDimension {
        variable: VariableId,
        key: brera_core::EraString,
    },
    GetNumDimensionFirst {
        variable: VariableId,
        key: ExprCode,
    },
    GetNumKeyAfterDimension {
        variable: VariableId,
        dimension: i64,
    },
    GetNumBKey {
        variable: VariableId,
        name: ExprCode,
    },
    GetNumBName {
        variable: VariableId,
        key: EraString,
    },
    GetNumBInvalid,
    XmlWriteback {
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
        updated: String,
        count: i64,
    },
    FormatValue {
        width: ExprCode,
        left: bool,
        #[serde(default)]
        translate_all: bool,
        #[serde(default)]
        numeric: bool,
    },
    FormatWidth {
        text: EraString,
        left: bool,
        #[serde(default)]
        numeric: bool,
    },
    DynamicVariableName {
        operation: DynamicVariableOperation,
        value: Option<ExprCode>,
        #[serde(default)]
        name: ExprCode,
    },
    DynamicVariableNameRepeat {
        operation: DynamicVariableOperation,
        source: String,
        value: Option<ExprCode>,
    },
    DynamicVariableIndex {
        operation: DynamicVariableOperation,
        source: String,
        target: Arc<VariableTarget>,
        next: usize,
        values: Vec<i64>,
        value: Option<ExprCode>,
    },
    DynamicVariableSetValue {
        source: String,
        target: Arc<VariableTarget>,
    },
    DynamicVariableSetIndex {
        source: String,
        target: Arc<VariableTarget>,
        next: usize,
        values: Vec<i64>,
        value: Value,
    },
    DynamicVariableSet {
        variable: VariableId,
        indices: Vec<i64>,
        value_type: ValueType,
    },
    DynamicVarSetName {
        input: DynamicVarSetInput,
        #[serde(default)]
        name: ExprCode,
    },
    DynamicVarSetNameRepeat {
        input: DynamicVarSetInput,
        source: String,
    },
    DynamicVarSetIndex {
        source: String,
        target: Arc<VariableTarget>,
        next: usize,
        values: Vec<i64>,
        arguments: Vec<Value>,
        has_value: bool,
        has_set_all_dimensions: bool,
        has_start: bool,
        has_end: bool,
    },
    DynamicVarSetArgument {
        source: String,
        target: Arc<VariableTarget>,
        expressions: Vec<ExprCode>,
        next: usize,
        values: Vec<Value>,
        has_value: bool,
        has_set_all_dimensions: bool,
        has_start: bool,
        has_end: bool,
    },
    DynamicMethodName {
        string_result: bool,
        fallback: Option<ExprCode>,
        arguments: Vec<Option<ExprCode>>,
    },
    EnumerateKeyword {
        registry: NameRegistry,
        operation: NameMatch,
        output: Option<VariableTarget>,
    },
    EnumerateOutputIndex {
        registry: NameRegistry,
        operation: NameMatch,
        keyword: String,
        output: VariableTarget,
        next: usize,
        values: Vec<i64>,
    },
    EnumFilesDirectory {
        pattern: Option<ExprCode>,
        recursive: Option<ExprCode>,
        output: Option<VariableId>,
    },
    EnumFilesExists {
        directory: String,
        pattern: Option<ExprCode>,
        recursive: Option<ExprCode>,
        output: Option<VariableId>,
    },
    EnumFilesPattern {
        directory: String,
        recursive: Option<ExprCode>,
        output: Option<VariableId>,
    },
    EnumFilesRecursive {
        directory: String,
        pattern: String,
        output: Option<VariableId>,
    },
    ArrayMultiSortExAscending {
        request: ArrayMultiSortExRequest,
    },
    ArrayMultiSortExFixed {
        request: ArrayMultiSortExRequest,
        ascending: bool,
    },
    ArrayMultiSortExKey {
        arrays: VariableId,
        ascending: bool,
        fixed_length: i64,
    },
    StringJoinDelimiter {
        request: StringJoinRequest,
    },
    StringJoinStart {
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
    },
    StringJoinCount {
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
        start: i64,
    },
    StringJoinIndex {
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
        start: i64,
        count: i64,
        next: usize,
        values: Vec<i64>,
    },
    ArrayAggregateStart {
        request: ArrayAggregateRequest,
    },
    ArrayAggregateEnd {
        request: ArrayAggregateRequest,
        start: i64,
    },
    ArrayAggregateIndex {
        request: ArrayAggregateRequest,
        start: i64,
        end: i64,
        next: usize,
        values: Vec<i64>,
    },
    ArrayCountMinimum {
        request: ArrayCountRequest,
    },
    ArrayCountMaximum {
        request: ArrayCountRequest,
    },
    ArrayCountStart {
        request: ArrayCountRequest,
    },
    ArrayCountEnd {
        request: ArrayCountRequest,
        start: i64,
    },
    ArrayCountIndex {
        request: ArrayCountRequest,
        start: i64,
        end: i64,
        next: usize,
        values: Vec<i64>,
    },
    ArrayCountMatchValue {
        request: ArrayCountRequest,
        start: i64,
        end: i64,
        prefix: Vec<i64>,
    },
    CharacterFindIndex {
        request: CharacterFindRequest,
        next: usize,
        values: Vec<i64>,
    },
    CharacterFindStart {
        request: CharacterFindRequest,
        fixed: Vec<i64>,
    },
    CharacterFindEnd {
        request: CharacterFindRequest,
        fixed: Vec<i64>,
        start: i64,
    },
    CharacterFindValue {
        request: CharacterFindRequest,
        fixed: Vec<i64>,
        start: i64,
        end: i64,
    },
    ArrayFindStart {
        request: ArrayFindRequest,
    },
    ArrayFindEnd {
        request: ArrayFindRequest,
        start: i64,
    },
    ArrayFindComplete {
        request: ArrayFindRequest,
        start: i64,
        end: i64,
    },
    ArrayFindIndex {
        request: ArrayFindRequest,
        start: i64,
        end: i64,
        complete: bool,
        next: usize,
        values: Vec<i64>,
    },
    ArrayFindValue {
        request: ArrayFindRequest,
        start: i64,
        end: i64,
        complete: bool,
        prefix: Vec<i64>,
    },
    MapGetKeysName {
        request: MapGetKeysRequest,
    },
    MapGetKeysOutput {
        name: brera_core::EraString,
        output: Option<VariableTarget>,
        #[serde(default)]
        generation: Option<u64>,
    },
    MapGetKeysIndex {
        name: brera_core::EraString,
        output: VariableTarget,
        #[serde(default)]
        generation: Option<u64>,
        next: usize,
        values: Vec<i64>,
    },
    DataTableSelectName {
        request: DataTableSelectRequest,
    },
    DataTableSelectFilter {
        name: EraString,
        sort: Option<ExprCode>,
        output: Option<VariableTarget>,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableSelectSort {
        name: EraString,
        filter: Option<String>,
        output: Option<VariableTarget>,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableColumnNames {
        output: Option<VariableId>,
    },
    DataTableCellSetValue {
        row_capture: u64,
        column: EraString,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_type: Option<ValueType>,
    },
    DataTableRowWriteName {
        request: DataTableRowWriteRequest,
    },
    DataTableRowWriteId {
        name: EraString,
        columns: VariableId,
        values: VariableId,
        count: ExprCode,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableRowWriteReserved {
        name: EraString,
        columns: VariableId,
        values: VariableId,
        count: ExprCode,
        generation: Option<u64>,
    },
    DataTableRowWriteCount {
        set: bool,
        name: EraString,
        id: Option<i64>,
        #[serde(default)]
        reserved_id: Option<i64>,
        columns: VariableId,
        values: VariableId,
        #[serde(default)]
        generation: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        row_capture: Option<u64>,
    },
    DataTableRowPairsName {
        request: DataTableRowPairsRequest,
    },
    DataTableRowPairsReserved {
        name: EraString,
        pairs: Vec<(ExprCode, Option<ExprCode>)>,
        generation: Option<u64>,
    },
    DataTableRowPairsId {
        name: EraString,
        pairs: Vec<(ExprCode, Option<ExprCode>)>,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableRowPairName {
        state: DataTableRowPairsState,
    },
    DataTableRowPairValue {
        state: DataTableRowPairsState,
        column: EraString,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_type: Option<ValueType>,
    },
    DataTableRowRemoveName {
        ids: VariableId,
        count: ExprCode,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableRowRemoveCount {
        name: EraString,
        ids: VariableId,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableToXmlName {
        schema_output: Option<VariableTarget>,
        #[serde(default)]
        generation: Option<u64>,
    },
    DataTableToXmlIndex {
        name: EraString,
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
        #[serde(default)]
        generation: Option<u64>,
    },
    XmlGetSource {
        request: XmlGetRequest,
    },
    XmlGetPath {
        by_name: bool,
        source: Value,
        output_argument: Option<ExprCode>,
        output_variable: Option<VariableId>,
        output_style: Option<ExprCode>,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
    },
    XmlGetOutput {
        by_name: bool,
        source: Value,
        path: String,
        output_style: Option<ExprCode>,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
    },
    XmlGetStyleBeforeOutput {
        by_name: bool,
        source: Value,
        path: String,
        output_argument: ExprCode,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
    },
    XmlGetOutputAfterStyle {
        by_name: bool,
        source: Value,
        path: String,
        output_style: i64,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
    },
    XmlGetStyle {
        by_name: bool,
        source: Value,
        path: String,
        output: Option<VariableId>,
        do_output: bool,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
        selection: Option<XmlSelection>,
    },
    XmlMutationSource {
        request: XmlMutationRequest,
    },
    XmlMutationSourceIndex {
        request: XmlMutationRequest,
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
    },
    XmlAddSource {
        request: XmlAddRequest,
    },
    XmlAddSourceIndex {
        request: XmlAddRequest,
        state: XmlAddState,
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
    },
    XmlReplaceSource {
        request: XmlReplaceRequest,
    },
    XmlReplaceSourceIndex {
        request: XmlReplaceRequest,
        state: XmlReplaceState,
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
    },
    XmlSetPath {
        request: XmlSetRequest,
        source: Value,
    },
    XmlSetValue {
        request: XmlSetRequest,
        source: Value,
        path: String,
    },
    XmlSetAllBeforeValue {
        request: XmlSetRequest,
        source: Value,
        path: String,
    },
    XmlSetStyleBeforeValue {
        request: XmlSetRequest,
        source: Value,
        path: String,
        set_all: bool,
    },
    XmlSetFinish {
        request: XmlSetRequest,
        source: Value,
        path: String,
        set_all: bool,
        style: i64,
    },
    XmlSetAll {
        by_name: bool,
        source_location: Option<VariableLocation>,
        source: Value,
        path: String,
        value: String,
        style: Option<ExprCode>,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
    },
    XmlSetStyle {
        by_name: bool,
        source_location: Option<VariableLocation>,
        source: Value,
        path: String,
        value: String,
        set_all: bool,
        #[serde(default)]
        source_identity: Option<XmlDocumentIdentity>,
    },
    XmlRemovePath {
        request: XmlRemoveRequest,
        source: Value,
    },
    XmlRemoveAll {
        request: XmlRemoveRequest,
        source: Value,
        path: String,
    },
    XmlAdd {
        request: XmlAddRequest,
        state: XmlAddState,
        stage: u8,
    },
    XmlAddOrdered {
        request: XmlAddRequest,
        state: XmlAddState,
        stage: u8,
    },
    XmlReplace {
        request: XmlReplaceRequest,
        state: XmlReplaceState,
        stage: u8,
    },
    XmlReplaceOrdered {
        request: XmlReplaceRequest,
        state: XmlReplaceState,
        stage: u8,
    },
    RegexMatchSource {
        request: RegexMatchRequest,
    },
    RegexMatchPattern {
        source: brera_core::EraString,
        output: Option<ExprCode>,
        group_count: Option<VariableTarget>,
        matches: Option<VariableTarget>,
    },
    RegexMatchOutput {
        source: brera_core::EraString,
        pattern: brera_core::EraString,
        #[serde(default)]
        counted: Option<i64>,
        group_count: Option<VariableTarget>,
        matches: Option<VariableTarget>,
    },
    RegexMatchGroupIndex {
        result: RegexMatchResult,
        target: VariableTarget,
        next: usize,
        values: Vec<i64>,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum BuiltinArgumentOrder {
    #[default]
    Source,
    FirstTwoReversed,
    LoadText,
    SaveText,
    DataTableCellGet,
    DataTableCellSet,
}

impl BuiltinArgumentOrder {
    fn for_builtin(builtin: u32) -> Self {
        if matches!(builtin, builtin_id::STRCOUNT | builtin_id::CONVERT) {
            Self::FirstTwoReversed
        } else if builtin == builtin_id::LOADTEXT {
            Self::LoadText
        } else if builtin == builtin_id::SAVETEXT {
            Self::SaveText
        } else if matches!(
            builtin,
            builtin_id::DT_CELL_GET | builtin_id::DT_CELL_GETS | builtin_id::DT_CELL_ISNULL
        ) {
            Self::DataTableCellGet
        } else if builtin == builtin_id::DT_CELL_SET {
            Self::DataTableCellSet
        } else {
            Self::Source
        }
    }

    fn source_index(self, position: usize, argument_count: usize) -> Option<usize> {
        if position >= argument_count {
            return None;
        }
        Some(match self {
            Self::Source => position,
            Self::FirstTwoReversed if argument_count >= 2 => match position {
                0 => 1,
                1 => 0,
                _ => position,
            },
            Self::FirstTwoReversed => position,
            Self::LoadText => {
                if position + 1 == argument_count {
                    0
                } else {
                    position + 1
                }
            }
            Self::SaveText if argument_count >= 2 => match position {
                0 => 0,
                n if n + 1 == argument_count => 1,
                n => n + 1,
            },
            Self::SaveText => position,
            Self::DataTableCellGet => match argument_count {
                4 => [0, 3, 1, 2][position],
                _ => position,
            },
            Self::DataTableCellSet => match argument_count {
                5 => [0, 4, 1, 2, 3][position],
                _ => position,
            },
        })
    }

    fn restore_source_order(self, mut values: Vec<Value>) -> Vec<Value> {
        match self {
            Self::FirstTwoReversed if values.len() >= 2 => values.swap(0, 1),
            Self::LoadText if values.len() >= 2 => values.rotate_right(1),
            Self::SaveText if values.len() >= 3 => values[1..].rotate_right(1),
            Self::DataTableCellGet if values.len() == 4 => {
                let source = values.clone();
                values = vec![
                    source[0].clone(),
                    source[2].clone(),
                    source[3].clone(),
                    source[1].clone(),
                ];
            }
            Self::DataTableCellSet if values.len() == 5 => {
                let source = values.clone();
                values = vec![
                    source[0].clone(),
                    source[2].clone(),
                    source[3].clone(),
                    source[4].clone(),
                    source[1].clone(),
                ];
            }
            _ => {}
        }
        values
    }
}

fn same_builtin_value_type(left: &Value, right: &Value) -> bool {
    std::mem::discriminant(left) == std::mem::discriminant(right)
}

impl ExpressionSink {
    fn xml_source_identity(&self) -> Option<&XmlDocumentIdentity> {
        match self {
            Self::XmlGetSource { request } => request.source_identity.as_ref(),
            Self::XmlGetPath {
                source_identity, ..
            }
            | Self::XmlGetOutput {
                source_identity, ..
            }
            | Self::XmlGetStyleBeforeOutput {
                source_identity, ..
            }
            | Self::XmlGetOutputAfterStyle {
                source_identity, ..
            }
            | Self::XmlGetStyle {
                source_identity, ..
            }
            | Self::XmlSetAll {
                source_identity, ..
            }
            | Self::XmlSetStyle {
                source_identity, ..
            } => source_identity.as_ref(),
            Self::XmlMutationSource { request } | Self::XmlMutationSourceIndex { request, .. } => {
                request.source_identity()
            }
            Self::XmlAddSource { request }
            | Self::XmlAddSourceIndex { request, .. }
            | Self::XmlAdd { request, .. }
            | Self::XmlAddOrdered { request, .. } => request.source_identity.as_ref(),
            Self::XmlReplaceSource { request }
            | Self::XmlReplaceSourceIndex { request, .. }
            | Self::XmlReplace { request, .. }
            | Self::XmlReplaceOrdered { request, .. } => request.source_identity.as_ref(),
            Self::XmlSetPath { request, .. }
            | Self::XmlSetValue { request, .. }
            | Self::XmlSetAllBeforeValue { request, .. }
            | Self::XmlSetStyleBeforeValue { request, .. }
            | Self::XmlSetFinish { request, .. } => request.source_identity.as_ref(),
            Self::XmlRemovePath { request, .. } | Self::XmlRemoveAll { request, .. } => {
                request.source_identity.as_ref()
            }
            Self::BuiltinGraphicsGuard { sink, .. } => sink.xml_source_identity(),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpressionArgumentJob {
    index: usize,
    code: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultArgumentJob {
    pub(super) target: VariableTarget,
    pub(super) code: ExprCode,
}

type ExpressionArgumentJobs = SmallVec<[ExpressionArgumentJob; 4]>;
type PreparedCallArguments = SmallVec<[Option<PreparedCallArgument>; 4]>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreparedCallDefaults {
    jobs: Vec<DefaultArgumentJob>,
    non_suspending: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallFrame {
    pub return_pc: u32,
    pub function: Option<u32>,
    pub frame_state: Vec<FrameVariableState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub temporary_state: Vec<FrameVariableState>,
    pub tail_reference_sources: Vec<VariableId>,
    pub event_dispatch: bool,
    pub event_single: bool,
    pub dispatch_remaining: Vec<u32>,
    pub dispatch_terminal: bool,
    pub expression_return_type: Option<ValueType>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameVariableState {
    pub variable: VariableId,
    pub scalar: Value,
    pub dense: Option<Vec<Value>>,
    pub dense_dirty: Option<Vec<bool>>,
    pub dense_dirty_indices: Option<Vec<usize>>,
    pub sparse: Vec<(Vec<i64>, Value)>,
    pub sparse_defaults: Vec<(Vec<i64>, Vec<u32>, Value)>,
    pub reference: Option<VariableId>,
    pub reference_storage: Option<u64>,
    pub storage: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceBinding {
    pub variable: VariableId,
    pub target: VariableId,
}

pub(super) const MAX_REFERENCE_STORAGES: usize = 4_096;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum PreparedCallArgument {
    Value(Value),
    Reference(VariableId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FrameInitializationCall {
    Statement {
        function: u32,
        values: PreparedCallArguments,
        tail: bool,
        span: Span,
        non_suspending_defaults: bool,
        frame_state: Vec<FrameVariableState>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        temporary_state: Vec<FrameVariableState>,
        reference_sources: Vec<VariableId>,
        tail_reference_sources: Vec<VariableId>,
    },
    Expression {
        function: u32,
        values: PreparedCallArguments,
        span: Span,
        return_type: ValueType,
        stop_depth: usize,
        non_suspending_defaults: bool,
        resume_after_host: bool,
        frame_state: Vec<FrameVariableState>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        temporary_state: Vec<FrameVariableState>,
        reference_sources: Vec<VariableId>,
    },
    Dispatch {
        function: u32,
        caller_function: Option<u32>,
        frame_state: Vec<FrameVariableState>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        temporary_state: Vec<FrameVariableState>,
        return_pc: u32,
        event_dispatch: bool,
        event_single: bool,
        dispatch_remaining: Vec<u32>,
        dispatch_terminal: bool,
        expression_return_type: Option<ValueType>,
    },
    Startup {
        function: u32,
    },
}

impl FrameInitializationCall {
    fn take_temporary_state(&mut self) -> Vec<FrameVariableState> {
        match self {
            Self::Statement {
                temporary_state, ..
            }
            | Self::Expression {
                temporary_state, ..
            }
            | Self::Dispatch {
                temporary_state, ..
            } => std::mem::take(temporary_state),
            Self::Startup { .. } => Vec::new(),
        }
    }
}

const MAX_EAGER_DENSE_ENTRIES: usize = 2_000_000;
const MAX_TEXT_WIDTH: usize = 16 * 1024 * 1024;
const MAX_HOTKEY_STATE_VALUES: usize = 1_000_000;
pub(super) const MAX_STRING_RESULT_BYTES: usize = 16 * 1024 * 1024;
pub(super) const MAX_DYNAMIC_RUNTIME_STRINGS: usize = 65_536;
const MAX_DYNAMIC_CACHE_ENTRIES: usize = 4_096;
pub(super) const MAX_DYNAMIC_FUNCTION_CACHE_BYTES: usize = 1024 * 1024;
const MAX_DYNAMIC_SOURCE_BYTES: usize = 64 * 1024;

fn next_dispatch(frame: &mut CallFrame, stop_stage: bool) -> Option<u32> {
    if stop_stage {
        while frame
            .dispatch_remaining
            .first()
            .is_some_and(|function| *function != DISPATCH_STAGE)
        {
            frame.dispatch_remaining.remove(0);
        }
    }
    while frame.dispatch_remaining.first() == Some(&DISPATCH_STAGE) {
        frame.dispatch_remaining.remove(0);
    }
    if frame.dispatch_remaining.is_empty() {
        None
    } else {
        Some(frame.dispatch_remaining.remove(0))
    }
}

struct ArraySliceTarget {
    variable: VariableId,
    prefix: Vec<i64>,
    length: usize,
}

type DenseVariableSpare = (Vec<Value>, Vec<bool>, Vec<usize>);
type FunctionVariableCaches = (
    Vec<VariableId>,
    Vec<Vec<VariableId>>,
    Vec<VariableId>,
    Vec<Vec<VariableId>>,
);

#[derive(Clone, Copy)]
enum CallTargetKind {
    Statement,
    Expression,
}

#[derive(Clone, Debug)]
enum VariableIds {
    Shared(Interner),
    Owned(NameMap<String, VariableId>),
}

impl Default for VariableIds {
    fn default() -> Self {
        Self::Owned(NameMap::default())
    }
}

impl VariableIds {
    fn from_program(program: &Program, variables: &Interner) -> Self {
        if variables.len() == program.variables.len()
            && variables.iter_values().eq(program.variables.iter())
        {
            Self::Shared(variables.clone())
        } else {
            Self::Owned(
                program
                    .variables
                    .iter()
                    .enumerate()
                    .map(|(id, name)| (name.clone(), id as VariableId))
                    .collect(),
            )
        }
    }

    fn get(&self, name: &str) -> Option<&VariableId> {
        match self {
            Self::Shared(variables) => variables.id_ref(name),
            Self::Owned(variables) => variables.get(name),
        }
    }

    #[cfg(test)]
    fn iter<'a>(&'a self) -> Box<dyn Iterator<Item = (&'a String, &'a VariableId)> + 'a> {
        match self {
            Self::Shared(variables) => Box::new(
                variables
                    .iter_values()
                    .filter_map(|name| variables.id_ref(name).map(|id| (name, id))),
            ),
            Self::Owned(variables) => Box::new(variables.iter()),
        }
    }
}

impl Index<&str> for VariableIds {
    type Output = VariableId;

    fn index(&self, name: &str) -> &Self::Output {
        self.get(name)
            .unwrap_or_else(|| panic!("variable `{name}` is not defined"))
    }
}

struct RuntimeMetadata {
    target_variables: Vec<Option<VariableId>>,
    global_target: Option<VariableId>,
    translation_indices: HashMap<String, Vec<usize>>,
    continuation_compatibility: OnceLock<ContinuationCompatibility>,
    compatibility_work: Mutex<Option<compatibility::CompatibilityHasher>>,
    function_ids: Arc<NameMap<String, u32>>,
    dynamic_variables: Interner,
    dynamic_strings: Interner,
    dynamic_index_names: Arc<ResolvedIndexNames>,
    character_templates_by_no: Arc<HashMap<(i64, bool), usize>>,
    character_templates_by_csv_no: Arc<HashMap<i64, usize>>,
    frame_global_variables: Arc<Vec<VariableId>>,
    function_frame_variables: Arc<Vec<Vec<VariableId>>>,
    frame_global_initializers: Arc<Vec<VariableId>>,
    function_frame_initializers: Arc<Vec<Vec<VariableId>>>,
    frame_suspending_initializers: Vec<bool>,
    parameter_slots: Vec<Option<Box<[variables::Slot]>>>,
    instruction_builtins: Arc<[Option<NonZeroU16>]>,
    frame_dense_lengths: Arc<Vec<Option<usize>>>,
    temporary_variables: HashSet<VariableId>,
    for_step_variables: HashSet<VariableId>,
    for_header_steps: HashMap<u32, VariableId>,
    row_transfers: HashMap<u32, row_transfer::Plan>,
    variable_ids: VariableIds,
    runtime_string_base: Arc<RuntimeStringBaseMetadata>,
}

fn has_for_step_name(program: &Program, id: VariableId) -> bool {
    program
        .variables
        .get(id as usize)
        .is_some_and(|name| TemporaryKind::ForStep.matches_prefix(name))
        && program
            .variable_layouts
            .get(id as usize)
            .is_some_and(|layout| {
                layout.value_type == ValueType::Integer
                    && layout.dimensions.is_empty()
                    && !layout.character
                    && !layout.constant
                    && !layout.reference
                    && layout.dynamic
                    && layout.computed == ComputedVariable::None
                    && !layout.forbidden
            })
}

fn for_header_steps(
    program: &Program,
    for_steps: &HashSet<VariableId>,
    row_transfers: &mut HashMap<u32, row_transfer::Plan>,
) -> HashMap<u32, VariableId> {
    let mut headers = HashMap::new();
    if for_steps.is_empty() {
        return headers;
    }
    for (pc, instruction) in program.code.iter().enumerate() {
        let Instruction::JumpIfLoopEnd(test) = instruction else {
            continue;
        };
        let step = test.step.variable;
        if !for_steps.contains(&step) {
            continue;
        }
        let mut cursor = pc;
        let mut previous = || loop {
            cursor = cursor.checked_sub(1)?;
            let instruction = program.code.get(cursor)?;
            if !matches!(instruction, Instruction::TrackBuiltin { .. }) {
                break Some((cursor, instruction));
            }
        };
        let Some((_, Instruction::Set(step_set))) = previous() else {
            continue;
        };
        let Some((_, Instruction::Set(end_set))) = previous() else {
            continue;
        };
        let Some((header, Instruction::Set(start_set))) = previous() else {
            continue;
        };
        if step_set.target == test.step
            && end_set.target == test.end
            && start_set.target == test.variable
            && let Ok(header) = u32::try_from(header)
        {
            headers.insert(header, step);
            if let Some(plan) = row_transfer::plan(program, pc as u32) {
                row_transfers.insert(pc as u32, plan);
            }
        }
    }
    headers
}

#[derive(Clone, Debug)]
struct RuntimeStringBaseMetadata {
    len: u32,
    digest: [u8; 32],
}

fn static_string_digest(strings: &[String]) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update((strings.len() as u64).to_le_bytes());
    for string in strings {
        digest.update((string.len() as u64).to_le_bytes());
        digest.update(string.as_bytes());
    }
    digest.finalize().into()
}

impl RuntimeMetadata {
    fn compatibility(&self, program: &Program) -> &ContinuationCompatibility {
        if let Some(value) = self.continuation_compatibility.get() {
            return value;
        }
        let mut work = self.compatibility_work.lock().expect("compatibility lock");
        self.continuation_compatibility
            .get_or_init(|| work.take().unwrap_or_default().finish(program))
    }

    fn prepare_compatibility_step(&self, program: &Program) -> bool {
        if self.continuation_compatibility.get().is_some() {
            return true;
        }
        let mut work = self.compatibility_work.lock().expect("compatibility lock");
        if self.continuation_compatibility.get().is_some() {
            return true;
        }
        let hasher = work.get_or_insert_with(Default::default);
        if let Some(value) = hasher.step(program) {
            let _ = self.continuation_compatibility.set(value);
            *work = None;
            true
        } else {
            false
        }
    }

    fn new(program: &Arc<Program>) -> Self {
        let (dynamic_variables, dynamic_strings, dynamic_index_names) =
            dynamic_compiler_context(program);
        let variable_ids = VariableIds::from_program(program, &dynamic_variables);
        let temporary_variables = program
            .functions
            .iter()
            .flat_map(|function| function.temporary_variables.iter().copied())
            .collect::<HashSet<_>>();
        let for_step_variables = temporary_variables
            .iter()
            .copied()
            .filter(|id| has_for_step_name(program, *id))
            .collect::<HashSet<_>>();
        let mut row_transfers = HashMap::new();
        let for_header_steps = for_header_steps(program, &for_step_variables, &mut row_transfers);

        let ignore_case = program.project_config.runtime_flag("IgnoreCase");
        let global_target = variable_ids
            .get("TARGET")
            .copied()
            .filter(|id| !temporary_variables.contains(id));
        let target_variables = program
            .functions
            .iter()
            .map(|function| {
                function
                    .local_names
                    .iter()
                    .zip(function.local_variables.iter().copied())
                    .rev()
                    .find_map(|(local, id)| {
                        (local == "TARGET"
                            || (ignore_case
                                && program.project_config.variable_name_key(local) == "TARGET"))
                            .then_some(id)
                    })
                    .or(global_target)
                    .filter(|id| !temporary_variables.contains(id))
            })
            .collect();

        let (
            frame_global_variables,
            function_frame_variables,
            frame_global_initializers,
            function_frame_initializers,
        ) = function_variable_caches(program, &variable_ids);
        let parameter_slots = program
            .functions
            .iter()
            .map(|function| {
                function
                    .parameters
                    .iter()
                    .map(|parameter| {
                        let target = &parameter.target;
                        let layout = program.variable_layouts.get(target.variable as usize)?;
                        if layout.dynamic {
                            return None;
                        }
                        variables::Slot::typed(
                            program,
                            target.variable,
                            &target.indices,
                            true,
                            layout.value_type,
                        )
                    })
                    .collect::<Option<Box<[_]>>>()
            })
            .collect();
        let frame_suspending_initializers = function_frame_initializers
            .iter()
            .chain(std::iter::once(&frame_global_initializers))
            .map(|variables| {
                variables.iter().any(|&variable| {
                    program
                        .variable_layouts
                        .get(variable as usize)
                        .is_some_and(|layout| {
                            layout
                                .initial_values
                                .iter()
                                .any(frame::initializer_suspends)
                        })
                })
            })
            .collect();
        let (character_templates_by_no, character_templates_by_csv_no) =
            character_template_indices(program);
        let runtime_string_base = Arc::new(RuntimeStringBaseMetadata {
            len: u32::try_from(program.strings.len()).unwrap_or(u32::MAX),
            digest: static_string_digest(&program.strings),
        });
        Self {
            target_variables,
            global_target,
            translation_indices: program
                .translations
                .tables
                .iter()
                .filter_map(|(name, rows)| {
                    if rows.len() < 128 {
                        return None;
                    }
                    let mut indices: Vec<_> = (0..rows.len()).collect();
                    indices.sort_by(|&a, &b| rows[a].0.cmp(&rows[b].0).then(a.cmp(&b)));
                    Some((name.clone(), indices))
                })
                .collect(),
            continuation_compatibility: OnceLock::new(),
            compatibility_work: Mutex::new(None),
            function_ids: Arc::new(function_ids(program)),
            dynamic_variables,
            dynamic_strings,
            dynamic_index_names: Arc::new(dynamic_index_names),
            character_templates_by_no: Arc::new(character_templates_by_no),
            character_templates_by_csv_no: Arc::new(character_templates_by_csv_no),
            frame_global_variables: Arc::new(frame_global_variables),
            function_frame_variables: Arc::new(function_frame_variables),
            frame_global_initializers: Arc::new(frame_global_initializers),
            function_frame_initializers: Arc::new(function_frame_initializers),
            frame_suspending_initializers,
            parameter_slots,
            instruction_builtins: Arc::from(instruction_builtin_sites(program).into_boxed_slice()),
            frame_dense_lengths: Arc::new(planned_dense_lengths(program)),
            temporary_variables,
            for_step_variables,
            for_header_steps,
            row_transfers,
            variable_ids,
            runtime_string_base,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedValue {
    pub variable: VariableId,
    pub indices: Vec<i64>,
    pub value: Value,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SparseDefault {
    pub variable: VariableId,
    pub indices: Vec<i64>,
    pub dimensions: Vec<u32>,
    pub value: Value,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproximationEvent {
    pub builtin: String,
    pub reason: String,
    pub span: Span,
    pub count: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExecutionSummary {
    pub functions: Vec<String>,
    pub builtins: Vec<String>,
    pub special_capabilities: Vec<String>,
}

#[derive(Clone, Copy)]
struct GenerationProjection {
    actual: u64,
    logical: u64,
}

impl GenerationProjection {
    fn project(self, generation: u64) -> u64 {
        self.logical
            .wrapping_add(generation.wrapping_sub(self.actual))
    }
}

#[derive(Clone)]
struct LiveReferenceStorage {
    frame: FrameVariableState,
    positions: OnceLock<SparsePositions>,
}

#[derive(Clone)]
struct SparsePositions {
    slots: HashMap<Vec<i64>, usize>,
    // Fenwick tree maps stable insertion slots to positions in the ordered frame.
    ranks: Vec<usize>,
}

#[derive(Clone)]
struct VmDataState {
    variables: Vec<Value>,
    dense_variables: Vec<Option<Vec<Value>>>,
    dense_dirty: Vec<Option<Vec<bool>>>,
    dense_dirty_indices: Vec<Option<Vec<usize>>>,
    frame_dense_lengths: Arc<Vec<Option<usize>>>,
    indexed_variables: SparseVariables,
    sparse_defaults: SparseDefaults,
    sparse_variable_ids: foldhash::HashSet<VariableId>,
    reference_bindings: HashMap<VariableId, VariableId>,
    reference_storages: HashMap<u64, LiveReferenceStorage>,
    reference_storage_bindings: HashMap<VariableId, u64>,
    next_reference_storage: u64,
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
    data_tables: DataTables,
    data_table_generations: IndexMap<EraString, u64>,
    data_table_next_generation: u64,
    retired_data_tables: IndexMap<u64, DataTable>,
    translation_memory: TranslationMemoryState,
    rng: Sfmt19937,
}

#[derive(Default)]
struct ActiveReceivers {
    maps: HashSet<u64>,
    tables: HashSet<u64>,
    sprites: HashSet<u64>,
    rows: HashSet<u64>,
    xml_bytes: Option<usize>,
}

pub struct Vm {
    #[cfg(target_arch = "wasm32")]
    jit: jit::Cache,
    #[cfg(feature = "vm-profile")]
    profile: profile::Profile,
    program: Arc<Program>,
    snapshot_program_id: u64,

    map_allocation: Option<(usize, usize)>,
    xml_query_cache: Vec<(EraString, XmlArena, usize)>,
    xml_live_arenas: HashSet<u64>,
    xml_cleanup_pending: HashMap<u64, EraString>,
    data_table_append_allocation: Option<(EraString, Option<u64>, usize)>,
    data_table_append_allocation_lru: Vec<(EraString, Option<u64>, usize)>,
    data_table_index_cache: Option<(
        EraString,
        Option<u64>,
        crate::data_table::DataTableIndexCache,
    )>,
    data_table_index_cache_lru: Vec<(
        EraString,
        Option<u64>,
        crate::data_table::DataTableIndexCache,
    )>,
    data_table_sibling_cache: Option<(EraString, Option<u64>, usize)>,
    metadata: Arc<RuntimeMetadata>,
    host_initial_values: HashMap<VariableId, InitialValue>,
    data: VmDataState,
    frame_dense_spares: frame::FrameDenseSpares,
    frame_state_spares: Vec<Vec<FrameVariableState>>,
    expression_frame_spare: Vec<expression_machine::ExpressionFrame>,
    pc: u32,
    current_function: Option<u32>,
    call_stack: Vec<CallFrame>,
    output: OutputTransaction,
    startup_output_pending: bool,
    startup_phase: bool,
    startup_report_line_count: i64,
    pending_event: Option<VmEvent>,
    pending_begin: Option<PendingBegin>,
    pending_expressions: Vec<PendingExpression>,
    active_receivers: Vec<Option<ActiveReceivers>>,
    data_table_row_captures: BTreeMap<u64, DataTableRowCapture>,
    next_data_table_row_capture: u64,

    completed_expression_frame_call: Option<(usize, ValueType, Option<PreparedCallDefaults>)>,
    input: InputState,
    input_generation_projection: Option<GenerationProjection>,
    system_input: bool,
    host_wait: Option<HostWait>,
    pending_sprite_generation: Option<u64>,
    host_generation: u64,
    host_generation_projection: Option<GenerationProjection>,
    save_game: Option<SaveGameTask>,
    default_title: Option<DefaultTitleStage>,
    system_phase: RuntimePhase,
    shop_task: Option<ShopTask>,
    ablup_task: Option<AblupTask>,
    train_control: TrainControl,
    train_task: Option<TrainTask>,
    halted: bool,
    result: i64,
    function_result: Value,
    skip_display: bool,
    message_skip: bool,
    macro_message_skip: bool,
    macro_message_skip_stop_pending: bool,
    animation_interval_ms: u16,
    no_skip_depth: u32,
    alignment: String,
    kana_mode: u8,
    font_name: String,
    font_explicit: bool,
    font_style: u8,
    foreground_color: u32,
    background_color: u32,
    tooltip: TooltipState,
    flow_input: FlowInputState,
    hotkey_state: Option<Vec<i64>>,
    line_count: i64,
    is_timeout: bool,
    character_templates_by_no: Arc<HashMap<(i64, bool), usize>>,
    character_templates_by_csv_no: Arc<HashMap<i64, usize>>,
    data_table_query_cache:
        HashMap<(EraString, String, String), crate::data_table_query::DataTableQueryPlan>,
    function_ids: Arc<NameMap<String, u32>>,
    dynamic_function_ids: NameMap<String, Option<u32>>,
    dynamic_function_cache_bytes: usize,
    variable_ids: VariableIds,
    frame_global_variables: Arc<Vec<VariableId>>,
    function_frame_variables: Arc<Vec<Vec<VariableId>>>,
    frame_global_initializers: Arc<Vec<VariableId>>,
    function_frame_initializers: Arc<Vec<Vec<VariableId>>>,
    dynamic_variables: Interner,
    dynamic_strings: Interner,
    dynamic_index_names: Arc<ResolvedIndexNames>,
    dynamic_targets: HashMap<Option<u32>, HashMap<String, Arc<VariableTarget>>>,
    dynamic_target_count: usize,
    dynamic_target_candidates: Vec<Option<u64>>,
    dynamic_expressions: HashMap<(Option<u32>, String), ExprCode>,
    dynamic_forms: HashMap<(Option<u32>, String), ExprCode>,
    regex_cache: HashMap<String, CompiledRegex>,
    array_find_cache: foldhash::HashMap<VariableId, CachedSearches>,
    array_find_cache_entries: usize,
    array_find_cache_bytes: usize,
    approximations: Vec<ApproximationEvent>,
    executed_functions: Vec<bool>,
    executed_builtins: Vec<bool>,
    instruction_builtins: Arc<[Option<NonZeroU16>]>,
    debugger: Option<debugger::Debugger>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ArrayFindCacheKey {
    prefix: Vec<i64>,
    start: i64,
    end: i64,
    last: bool,
    complete: bool,
    comparison: ArrayFindComparison,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ExactSearchScope {
    start: i64,
    end: i64,
    last: bool,
}

#[derive(Clone, Debug, Default)]
struct CachedSearches {
    entries: HashMap<ArrayFindCacheKey, i64>,
    exact_scope: Option<ExactSearchScope>,
    bytes: usize,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum ArrayFindComparison {
    Integer(i64),
    String(brera_core::EraString),
}

impl Vm {
    pub fn prepare_compatibility_step(&self) -> bool {
        self.metadata.prepare_compatibility_step(&self.program)
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    pub fn resolve_hotkey(&self, key_data: i32) -> Result<Option<i64>, RuntimeFault> {
        let Some(program) = &self.program.hotkey else {
            return Ok(None);
        };
        let Some(state) = &self.hotkey_state else {
            return Ok(None);
        };
        let mut pc = 0_usize;
        while let Some(instruction) = program.code.get(pc) {
            match instruction {
                HotkeyInstruction::JumpIfFalse {
                    target,
                    expression,
                    span,
                } => {
                    if self.hotkey_expression(expression, key_data, state, *span)? == 0 {
                        pc = *target as usize;
                    } else {
                        pc += 1;
                    }
                }
                HotkeyInstruction::Return { expression, span } => {
                    return Ok(Some(
                        self.hotkey_expression(expression, key_data, state, *span)?,
                    ));
                }
            }
        }
        Ok(None)
    }

    pub fn hotkey_available(&self) -> bool {
        self.program.hotkey.is_some()
    }

    fn hotkey_expression(
        &self,
        expression: &HotkeyExpression,
        key_data: i32,
        state: &[i64],
        span: Span,
    ) -> Result<i64, RuntimeFault> {
        let read_state = |index: u32| {
            state.get(index as usize).copied().ok_or_else(|| {
                self.runtime_fault(
                    "E_HOTKEY_INDEX",
                    "HOTKEY.ERB state index is outside the initialized state array",
                    span,
                )
            })
        };
        match expression {
            HotkeyExpression::Number { value } => Ok(i64::from(*value)),
            HotkeyExpression::KeyEquals { value } => Ok(i64::from(key_data == *value)),
            HotkeyExpression::StateEquals { index, value } => {
                Ok(i64::from(read_state(*index)? == *value))
            }
            HotkeyExpression::StateGet { index } => Ok(read_state(*index)? as i32 as i64),
        }
    }

    pub fn new(program: impl Into<Arc<Program>>) -> Self {
        Self::new_with_load_label(program, !cfg!(test))
    }

    #[doc(hidden)]
    pub fn new_without_load_label(program: impl Into<Arc<Program>>) -> Self {
        Self::new_with_load_label(program, false)
    }

    fn new_with_load_label(program: impl Into<Arc<Program>>, load_label: bool) -> Self {
        let program = program.into();
        let metadata = Arc::new(RuntimeMetadata::new(&program));
        Self::new_with_metadata(program, load_label, metadata)
    }

    fn new_with_metadata(
        program: Arc<Program>,
        load_label: bool,
        metadata: Arc<RuntimeMetadata>,
    ) -> Self {
        Self::new_with_metadata_inner(program, load_label, metadata, true)
    }

    fn new_without_initial_data(program: Arc<Program>, metadata: Arc<RuntimeMetadata>) -> Self {
        Self::new_with_metadata_inner(program, false, metadata, false)
    }

    fn new_with_metadata_inner(
        program: Arc<Program>,
        load_label: bool,
        metadata: Arc<RuntimeMetadata>,
        initialize: bool,
    ) -> Self {
        let approximations = program
            .compile_approximations
            .iter()
            .map(|event| ApproximationEvent {
                builtin: event.builtin.clone(),
                reason: event.reason.clone(),
                span: event.span,
                count: event.count,
            })
            .collect();
        let foreground_color = program.project_config.foreground_color;
        let background_color = program.project_config.background_color;
        let font_name = program.project_config.font_name.clone();
        let tooltip = TooltipState {
            font: font_name.clone(),
            ..TooltipState::default()
        };
        let current_function = program.entry;
        let default_title = current_function
            .is_none()
            .then_some(DefaultTitleStage::Render);
        let entry = current_function
            .and_then(|id| program.function(id))
            .map_or(0, |function| function.entry);
        let mut executed_functions = vec![false; program.functions.len()];
        if let Some(function) = current_function
            && let Some(executed) = executed_functions.get_mut(function as usize)
        {
            *executed = true;
        }
        let executed_builtins = vec![false; BUILTINS.len()];
        let variables = program
            .variable_layouts
            .iter()
            .enumerate()
            .map(|(id, layout)| {
                if metadata.for_step_variables.contains(&(id as VariableId)) {
                    Value::Empty
                } else {
                    default_value(layout)
                }
            })
            .collect::<Vec<_>>();
        let variable_count = program.variable_layouts.len();
        let dense_variables = vec![None; variable_count];
        let mut vm = Self {
            snapshot_program_id: program.program_id,
            #[cfg(target_arch = "wasm32")]
            jit: Default::default(),
            #[cfg(feature = "vm-profile")]
            profile: Default::default(),

            map_allocation: None,
            xml_query_cache: Vec::new(),
            xml_live_arenas: HashSet::new(),
            xml_cleanup_pending: HashMap::new(),
            data_table_append_allocation: None,
            data_table_append_allocation_lru: Vec::new(),
            data_table_index_cache: None,
            data_table_index_cache_lru: Vec::new(),
            data_table_sibling_cache: None,
            program,
            metadata: metadata.clone(),
            host_initial_values: HashMap::new(),
            data: VmDataState {
                variables,
                dense_variables,
                dense_dirty: vec![None; variable_count],
                dense_dirty_indices: vec![None; variable_count],
                frame_dense_lengths: metadata.frame_dense_lengths.clone(),
                indexed_variables: SparseVariables::new(),
                sparse_defaults: SparseDefaults::new(),
                sparse_variable_ids: Default::default(),
                reference_bindings: HashMap::new(),
                reference_storages: HashMap::new(),
                reference_storage_bindings: HashMap::new(),
                next_reference_storage: 1,
                character_count: 0,
                string_maps: StringMaps::new(),
                string_map_generations: IndexMap::new(),
                string_map_next_generation: 1,
                retired_string_maps: IndexMap::new(),
                xml_documents: XmlDocuments::new(),
                xml_document_ids: XmlDocumentIds::new(),
                xml_document_next_id: 1,
                xml_retired_documents: XmlRetiredDocuments::new(),
                xml_arenas: BTreeMap::new(),
                data_tables: DataTables::new(),
                data_table_generations: IndexMap::new(),
                data_table_next_generation: 1,
                retired_data_tables: IndexMap::new(),
                translation_memory: TranslationMemoryState::default(),
                rng: Sfmt19937::new(1),
            },
            frame_dense_spares: frame::FrameDenseSpares::new(&metadata.frame_global_variables),
            frame_state_spares: Vec::new(),
            expression_frame_spare: Vec::new(),
            pc: entry,
            current_function,
            call_stack: Vec::new(),
            output: OutputTransaction::default(),
            startup_output_pending: false,
            startup_phase: true,
            startup_report_line_count: 0,
            pending_event: None,
            pending_begin: None,
            pending_expressions: Vec::new(),
            active_receivers: Vec::new(),
            data_table_row_captures: BTreeMap::new(),
            next_data_table_row_capture: 0,

            completed_expression_frame_call: None,
            input: InputState::default(),
            input_generation_projection: None,
            system_input: false,
            host_wait: None,
            pending_sprite_generation: None,
            host_generation: 0,
            host_generation_projection: None,
            save_game: None,
            default_title,
            system_phase: if current_function.is_some() {
                RuntimePhase::Normal
            } else {
                RuntimePhase::Title
            },
            shop_task: None,
            ablup_task: None,
            train_control: TrainControl::default(),
            train_task: None,
            halted: false,
            result: 0,
            function_result: Value::Int(0),
            skip_display: false,
            message_skip: false,
            macro_message_skip: false,
            macro_message_skip_stop_pending: false,
            animation_interval_ms: 0,
            no_skip_depth: 0,
            alignment: "LEFT".into(),
            kana_mode: 0,
            font_name,
            font_explicit: false,
            font_style: 0,
            foreground_color,
            background_color,
            tooltip,
            flow_input: FlowInputState::default(),
            hotkey_state: None,
            line_count: 0,
            is_timeout: false,
            character_templates_by_no: metadata.character_templates_by_no.clone(),
            character_templates_by_csv_no: metadata.character_templates_by_csv_no.clone(),
            data_table_query_cache: HashMap::new(),
            function_ids: metadata.function_ids.clone(),
            dynamic_function_ids: NameMap::default(),
            dynamic_function_cache_bytes: 0,
            variable_ids: metadata.variable_ids.clone(),
            frame_global_variables: metadata.frame_global_variables.clone(),
            function_frame_variables: metadata.function_frame_variables.clone(),
            frame_global_initializers: metadata.frame_global_initializers.clone(),
            function_frame_initializers: metadata.function_frame_initializers.clone(),
            dynamic_variables: metadata.dynamic_variables.clone(),
            dynamic_strings: metadata.dynamic_strings.clone(),
            dynamic_index_names: metadata.dynamic_index_names.clone(),
            dynamic_targets: HashMap::new(),
            dynamic_target_count: 0,
            dynamic_target_candidates: Vec::new(),
            dynamic_expressions: HashMap::new(),
            dynamic_forms: HashMap::new(),
            regex_cache: HashMap::new(),
            array_find_cache: Default::default(),
            array_find_cache_entries: 0,
            array_find_cache_bytes: 0,
            approximations,
            executed_functions,
            executed_builtins,
            instruction_builtins: metadata.instruction_builtins.clone(),
            debugger: None,
        };
        if !initialize {
            vm.set_current_function(None);
            vm.halted = true;
            vm.default_title = None;
            vm.startup_phase = false;
            return vm;
        }
        let function_dynamic_variables = vm
            .program
            .functions
            .iter()
            .flat_map(|function| function.local_variables.iter().copied())
            .filter(|variable| {
                vm.program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| layout.dynamic)
            })
            .collect::<HashSet<_>>();
        for variable in 0..vm.program.variables.len() as VariableId {
            if function_dynamic_variables.contains(&variable) {
                continue;
            }
            if let Err(event) = vm.initialize_variable(variable) {
                vm.pending_event = Some(event);
                break;
            }
        }
        for initial in vm.program.initial_variables.clone() {
            let value = match initial.value {
                InitialValue::Int(value) => Value::Int(value),
                InitialValue::String(value) => Value::String(value),
            };
            vm.set_internal(initial.variable, initial.indices, value);
        }
        if let Some(function) = current_function {
            if vm.frame_has_suspending_initializer(function) {
                let initialization = FrameInitializationCall::Startup { function };
                match vm.reset_frame_variables_for_call(function, initialization) {
                    Ok(Some(VmEvent::Fault { fault })) => {
                        vm.pending_event = Some(VmEvent::Fault { fault });
                    }
                    Ok(Some(_)) | Ok(None) => {}
                    Err(event) => vm.pending_event = Some(event),
                }
            } else if let Err(event) = vm.reset_frame_variables(Some(function)) {
                vm.pending_event = Some(event);
            }
        }
        vm.reset_runtime_defaults();
        if current_function.is_some()
            && vm.foreground_color != brera_core::ProjectConfig::default().foreground_color
        {
            vm.output.push(OutputOp::Color {
                rgb: Some(vm.foreground_color),
            });
        }
        let display_report = matches!(
            crate::config::get(&vm.program.project_config, "DisplayReport"),
            Some(brera_core::ProjectConfigValue::Int(value)) if value != 0
        );
        if load_label && !display_report && !vm.program.project_config.load_label.is_empty() {
            vm.output.push(OutputOp::SingleLine {
                text: vm.program.project_config.load_label.clone().into(),
            });
            vm.startup_output_pending = true;
        }
        vm
    }

    pub(super) fn mark_for_header(&mut self, pc: u32) {
        let Some(id) = self.metadata.for_header_steps.get(&pc).copied() else {
            return;
        };
        if let Some(slot @ Value::Empty) = self.data.variables.get_mut(id as usize) {
            *slot = Value::Int(0);
        }
    }

    pub(super) fn for_step_uninitialized(&self, id: VariableId) -> bool {
        self.metadata.for_step_variables.contains(&id)
            && matches!(self.data.variables.get(id as usize), Some(Value::Empty))
    }

    pub fn run(&mut self, budget: u32) -> VmEvent {
        self.prune_retired_receivers();
        let event = self.run_until(budget, None);
        #[cfg(target_arch = "wasm32")]
        {
            self.jit.fuel = 0;
            self.jit.sites.probe = None;
        }
        #[cfg(target_arch = "wasm32")]
        if matches!(
            event,
            VmEvent::NeedInput { .. } | VmEvent::Halt { .. } | VmEvent::Fault { .. }
        ) {
            self.jit.report(&self.program);
        }
        event
    }

    fn reset_console_style(&mut self) {
        let foreground_color = self.program.project_config.foreground_color;
        if self.foreground_color != foreground_color {
            self.foreground_color = foreground_color;
            self.output.push(OutputOp::Color {
                rgb: Some(foreground_color),
            });
        }
        if self.font_explicit {
            self.font_name
                .clone_from(&self.program.project_config.font_name);
            self.font_explicit = false;
            self.output.push(OutputOp::Font { name: None });
        }
        if self.font_style != 0 {
            self.font_style = 0;
            self.output.push(OutputOp::Style { bits: 0 });
        }
        if self.alignment != "LEFT" {
            self.alignment = "LEFT".into();
            self.output.push(OutputOp::Alignment {
                value: self.alignment.clone(),
            });
        }
    }

    fn rule_op(&self) -> OutputOp {
        let pattern = &self.program.project_config.draw_line_string;
        OutputOp::Rule {
            pattern: Some(if pattern.is_empty() {
                "-".into()
            } else {
                pattern.clone()
            }),
        }
    }

    pub fn suspend_host(&mut self, request: HostRequest) -> Result<VmEvent, RuntimeFault> {
        self.suspend_host_with(request, HostContinuation::Result, Span::default())
    }

    fn suspend_host_with(
        &mut self,
        mut request: HostRequest,
        continuation: HostContinuation,
        span: Span,
    ) -> Result<VmEvent, RuntimeFault> {
        if self.halted {
            return Err(self.runtime_fault("E_HOST_STATE", "VM is halted", span));
        }
        if !host_contract::is_valid(&request, &continuation) {
            return Err(self.runtime_fault(
                "E_HOST_STATE",
                "host request and continuation contract mismatch",
                span,
            ));
        }
        if self.host_wait.is_some() {
            return Err(self.runtime_fault(
                "E_HOST_STATE",
                "VM is already waiting for a host response",
                Span::default(),
            ));
        }
        let references = self.sprite_generation_references();
        if let HostRequest::Graphics {
            retained_sprites, ..
        }
        | HostRequest::SpriteCreated {
            retained_sprites, ..
        } = &mut request
        {
            *retained_sprites = (!references.is_empty()).then_some(references);
        }
        self.host_generation = self.host_generation.wrapping_add(1).max(1);
        let wait = HostWait {
            id: self.host_generation,
            request,
            continuation,
            span,
        };
        let event = wait.event();
        self.host_wait = Some(wait);
        Ok(event)
    }

    fn check_save_document(&self, document: &SaveDocument) -> (i64, String) {
        let code = self.integer_variable("GAMEBASE_GAMECODE");
        if document.code != 0 && document.code != code {
            return (2, "異なるゲームのセーブデータです".into());
        }
        if !self.save_version_compatible(document.version) {
            return (3, "セーブデータのバーションが異なります".into());
        }
        (0, document.description.clone())
    }

    pub(in crate::vm) fn save_version_compatible(&self, saved: i64) -> bool {
        if !self.program.gamebase_version_defined && saved != 1000 {
            return true;
        }
        let version = self.integer_variable("GAMEBASE_VERSION");
        let minimum = self.integer_variable("GAMEBASE_ALLOWVERSION");
        saved >= minimum || saved == version
    }

    fn store_host_result(&mut self, result: i64, text: String) {
        for (name, value) in [
            ("RESULT", Value::Int(result)),
            ("RESULTS", Value::String(text)),
        ] {
            if let Some(variable) = self
                .program
                .variables
                .iter()
                .position(|value| value == name)
            {
                self.set_internal(variable as u32, Vec::new(), value);
            }
        }
    }

    fn resume_find_data(
        &mut self,
        response: HostResponse,
        span: Span,
        pattern: &str,
        prefix: &str,
        builtin: &str,
    ) -> Result<(), RuntimeFault> {
        let (paths, found) = match response {
            HostResponse::Paths { paths, found } => (paths, found),
            HostResponse::Error { message } => {
                return Err(self.runtime_fault("E_HOST_REQUEST", &message, span));
            }
            _ => {
                return Err(self.runtime_fault(
                    "E_HOST_RESPONSE",
                    &format!("{builtin} expected a path list response"),
                    span,
                ));
            }
        };
        if !found {
            self.push_expression_host_or_fault(Value::Int(0), span)?;
            return Ok(());
        }
        let file_pattern = format!("{prefix}{pattern}.dat");
        let capacity = match self.string_results_capacity(None, span) {
            Ok(capacity) => capacity,
            Err(fault) => {
                return Err(fault);
            }
        };
        let mut count = 0_i64;
        let mut names = Vec::with_capacity(capacity.min(paths.len()));
        for name in paths
            .iter()
            .filter_map(|path| path.rsplit(['/', '\\']).next())
            .filter(|name| wildcard_match_ignore_ascii_case(&file_pattern, name))
            .filter_map(|name| data_file_name(name, prefix))
        {
            count = count.checked_add(1).ok_or_else(|| {
                self.runtime_fault("E_HOST_PATH_LIMIT", "matching file count overflowed", span)
            })?;
            if names.len() < capacity {
                names.push(name.to_owned());
            }
        }
        self.write_string_results(&names, None, span)?;
        self.push_expression_host_or_fault(Value::Int(count), span)?;
        Ok(())
    }

    fn store_host_results(&mut self, values: &[i64]) {
        let Some(variable) = self.variable_ids.get("RESULT").copied() else {
            return;
        };
        for (index, value) in values.iter().copied().enumerate() {
            self.set_internal(variable, vec![index as i64], Value::Int(value));
        }
    }

    pub(super) fn expression_machine(
        &mut self,
        code: ExprCode,
        span: Span,
        try_translate: bool,
    ) -> ExpressionMachine {
        let packed = self
            .program
            .translations
            .source_context(span.source, span.line);
        let frames = std::mem::take(&mut self.expression_frame_spare);
        ExpressionMachine::new_with_frames(
            code,
            ExpressionTranslation {
                table: brera_core::TranslationTable::from_context(packed),
                try_translate,
                suppress_all_fallback: brera_core::TranslationTable::context_suppresses_fallback(
                    packed,
                ),
                all_reads: false,
            },
            frames,
        )
    }

    fn continuation_try_translates(
        &self,
        continuation: &ExpressionContinuation,
        span: Span,
    ) -> bool {
        match continuation {
            ExpressionContinuation::Print { .. }
            | ExpressionContinuation::PrintSingle { .. }
            | ExpressionContinuation::PrintButton { .. }
            | ExpressionContinuation::PrintStatus { .. }
            | ExpressionContinuation::PrintData { .. }
            | ExpressionContinuation::StringLength { .. }
            | ExpressionContinuation::ReuseLine => true,
            ExpressionContinuation::HtmlPrint { .. } | ExpressionContinuation::HtmlPrintIsland => {
                let context = self
                    .program
                    .translations
                    .source_context(span.source, span.line);
                brera_core::TranslationTable::context_enables_html(context)
            }
            _ => false,
        }
    }

    fn start_print_expression(
        &mut self,
        code: ExprCode,
        options: PrintOptions,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, true);
        self.continue_expression(PendingExpression::Print {
            machine,
            debug: false,
            plain: options.plain,
            newline: options.newline,
            column: options.column,
            kana: options.kana,
            default_color: options.default_color,
            span,
        })
    }

    fn start_debug_print_expression(
        &mut self,
        code: ExprCode,
        newline: bool,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, false);
        self.continue_expression(PendingExpression::Print {
            machine,
            debug: true,
            plain: false,
            newline,
            column: None,
            kana: false,
            default_color: false,
            span,
        })
    }

    fn start_values_expression(
        &mut self,
        expressions: Vec<ExprCode>,
        continuation: ExpressionContinuation,
        span: Span,
    ) -> Option<VmEvent> {
        let Some(first) = expressions.first() else {
            return self.finish_values_expression(Vec::new(), continuation, span);
        };
        let try_translate = self.continuation_try_translates(&continuation, span);
        if !try_translate
            && expressions.len() == 1
            && let Some(value) = self.plain_argument(first, span)
        {
            return self.finish_values_expression(vec![value], continuation, span);
        }
        let mut machine = self.expression_machine(first.clone(), span, try_translate);
        if matches!(&continuation, ExpressionContinuation::StringLength { .. }) {
            let translation = &mut machine.frames[0].translation;
            translation.table = brera_core::TranslationTable::All;
            translation.all_reads = true;
        }
        self.continue_expression(PendingExpression::Values {
            machine,
            expressions,
            next: 1,
            values: Vec::new(),
            continuation: Box::new(continuation),
            span,
        })
    }

    fn start_set_expression(
        &mut self,
        code: ExprCode,
        target: VariableTarget,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, false);
        self.continue_expression(PendingExpression::Set {
            machine,
            target,
            span,
        })
    }

    fn start_add_expression(
        &mut self,
        code: ExprCode,
        target: VariableTarget,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, false);
        self.continue_expression(PendingExpression::Add {
            machine,
            target,
            span,
        })
    }

    fn start_update_expression(
        &mut self,
        code: ExprCode,
        variable: VariableId,
        indices: Vec<i64>,
        operation: BinaryOp,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, false);
        self.continue_expression(PendingExpression::Update {
            machine,
            variable,
            indices,
            operation,
            span,
        })
    }

    fn start_jump_expression(
        &mut self,
        code: ExprCode,
        target: u32,
        span: Span,
    ) -> Option<VmEvent> {
        let machine = self.expression_machine(code, span, false);
        self.continue_expression(PendingExpression::JumpIfFalse {
            machine,
            target,
            span,
        })
    }

    fn resume_pending_expression(&mut self) -> Option<VmEvent> {
        let call = self
            .pending_expressions
            .last()
            .and_then(|pending| pending.machine().call);
        if let Some(call) = call {
            if self.call_stack.len() > call.return_depth {
                return None;
            }
            if self.call_stack.len() < call.return_depth {
                self.pending_expressions.clear();
                return Some(self.fault(
                    "E_EXPR_CONTROL",
                    "expression function unwound past its caller",
                    call.span,
                ));
            }
            let result = match self.expression_result(call.return_type, call.span) {
                Ok(value) => value,
                Err(event) => {
                    self.pending_expressions.clear();
                    return Some(event);
                }
            };
            let pending = self
                .pending_expressions
                .last_mut()
                .expect("checked pending expression");
            let machine = pending.machine_mut();
            machine.call = None;
            if let Err(message) = machine.push_value(result) {
                self.pending_expressions.clear();
                return Some(self.fault("E_EXPR_STATE", message, call.span));
            }
        }
        let pending = self.pending_expressions.pop()?;
        self.continue_expression(pending)
    }

    fn expression_call_active(&self) -> bool {
        self.pending_expressions
            .iter()
            .any(|pending| pending.machine().call.is_some())
    }

    fn non_suspending_default_active(&self) -> bool {
        self.pending_expressions.iter().any(|pending| {
            matches!(
                pending,
                PendingExpression::Values { continuation, .. }
                    if matches!(
                        continuation.as_ref(),
                        ExpressionContinuation::CallDefault {
                            non_suspending: true,
                            ..
                        }
                    )
            )
        })
    }

    fn pending_expression_span(&self) -> Span {
        self.pending_expressions
            .last()
            .map_or_else(Span::default, PendingExpression::span)
    }

    fn guard_expression_event(&mut self, event: VmEvent, span: Span) -> VmEvent {
        if self.non_suspending_default_active()
            && matches!(
                event,
                VmEvent::NeedInput { .. } | VmEvent::HostRequest { .. } | VmEvent::Halt { .. }
            )
        {
            self.pending_expressions.clear();
            self.host_wait = None;
            self.clear_expression_wait();
            return self.fault(
                "E_EXPR_SUSPEND",
                "async task argument defaults cannot suspend execution",
                span,
            );
        }
        if !self.expression_call_active() {
            return event;
        }
        if matches!(event, VmEvent::HostRequest { .. }) && self.host_wait.is_some() {
            return event;
        }
        match event {
            VmEvent::NeedInput { .. } => {
                self.pending_expressions.clear();
                self.clear_expression_wait();
                self.fault(
                    "E_EXPR_SUSPEND",
                    "expression functions cannot wait for input",
                    span,
                )
            }
            VmEvent::HostRequest { .. } => unreachable!("host request without host wait"),
            VmEvent::Halt { .. } => {
                self.pending_expressions.clear();
                self.clear_expression_wait();
                self.fault(
                    "E_EXPR_CONTROL",
                    "expression function terminated the runtime",
                    span,
                )
            }
            event => event,
        }
    }

    fn clear_expression_wait(&mut self) {
        self.input = InputState::restore(None, self.input.generation());
        self.system_input = false;
        self.is_timeout = false;
    }

    fn continue_expression(&mut self, mut pending: PendingExpression) -> Option<VmEvent> {
        let span = pending.span();
        let machine = pending.machine_mut();
        #[cfg(target_arch = "wasm32")]
        let progress = if self.jit.enabled {
            self.drive_compiled_calls(machine, span)
        } else {
            self.drive_expression(machine, span)
        };
        #[cfg(not(target_arch = "wasm32"))]
        let progress = self.drive_expression(machine, span);
        self.finish_expression_progress(pending, progress)
    }

    fn finish_expression_progress(
        &mut self,
        mut pending: PendingExpression,
        progress: Result<ExpressionProgress, VmEvent>,
    ) -> Option<VmEvent> {
        let span = pending.span();
        let machine = pending.machine_mut();
        match progress {
            Ok(ExpressionProgress::Complete(value)) => {
                if machine.frames.capacity() <= 8 {
                    let spare = &mut self.expression_frame_spare;
                    if machine.frames.capacity() > spare.capacity() {
                        *spare = std::mem::take(&mut machine.frames);
                    }
                }
                self.prune_xml_retired_documents();
                self.prune_retired_receivers();
                match pending {
                    PendingExpression::Print {
                        debug,
                        plain,
                        newline,
                        column,
                        kana,
                        default_color,
                        ..
                    } => {
                        if debug {
                            self.output.push(OutputOp::DebugText {
                                text: value.as_era_string(),
                            });
                            if newline {
                                self.output.push(OutputOp::DebugNewline);
                            }
                            return None;
                        }
                        let restore_color = self.begin_default_color(default_color);
                        let text = self.print_text(value.as_era_string(), kana);
                        match column {
                            Some(right) => self.push_column(text, right, None),
                            None if plain => self.output.push(OutputOp::PlainText { text }),
                            None => self.output.push(OutputOp::Text { text }),
                        }
                        if newline {
                            self.output.push(OutputOp::Newline);
                        }
                        self.end_default_color(restore_color);
                        None
                    }
                    PendingExpression::Set { target, span, .. } => self.start_values_expression(
                        target.indices,
                        ExpressionContinuation::Assign {
                            variable: target.variable,
                            value,
                            add: false,
                        },
                        span,
                    ),
                    PendingExpression::Add { target, span, .. } => self.start_values_expression(
                        target.indices,
                        ExpressionContinuation::Assign {
                            variable: target.variable,
                            value,
                            add: true,
                        },
                        span,
                    ),
                    PendingExpression::Update {
                        variable,
                        indices,
                        operation,
                        span,
                        ..
                    } => {
                        let indices =
                            match self.normalize_variable_indices(variable, &indices, span) {
                                Ok(indices) => indices,
                                Err(event) => return Some(event),
                            };
                        let current = self.get(variable, &indices).clone();
                        let value = match self.binary(operation, current, value, span) {
                            Ok(value) => value,
                            Err(event) => return Some(event),
                        };
                        self.set_checked(variable, indices, value, span).err()
                    }
                    PendingExpression::JumpIfFalse { target, .. } => {
                        if !value.truthy() {
                            self.pc = target;
                        }
                        None
                    }
                    PendingExpression::Return {
                        expressions,
                        next,
                        mut values,
                        function_value,
                        return_depth,
                        span,
                        ..
                    } => {
                        values.push(value);
                        if let Some(code) = expressions.get(next).cloned() {
                            let machine = self.expression_machine(code, span, false);
                            self.continue_expression(PendingExpression::Return {
                                machine,
                                expressions,
                                next: next + 1,
                                values,
                                function_value,
                                return_depth,
                                span,
                            })
                        } else {
                            self.finish_return(values, function_value, return_depth, span)
                                .or_else(|| self.resume_pending_expression())
                        }
                    }
                    PendingExpression::Values {
                        expressions,
                        next,
                        mut values,
                        continuation,
                        span,
                        ..
                    } => {
                        values.push(value);
                        if let Some(code) = expressions.get(next).cloned() {
                            let machine = self.expression_machine(
                                code,
                                span,
                                self.continuation_try_translates(&continuation, span),
                            );
                            self.continue_expression(PendingExpression::Values {
                                machine,
                                expressions,
                                next: next + 1,
                                values,
                                continuation,
                                span,
                            })
                        } else {
                            self.finish_values_expression(values, *continuation, span)
                        }
                    }
                }
            }
            Ok(ExpressionProgress::Suspended(event)) => {
                self.pending_expressions.push(pending);
                Some(event)
            }
            Ok(ExpressionProgress::Call { function, values }) => {
                let non_suspending_defaults = matches!(
                    &pending,
                    PendingExpression::Values { continuation, .. }
                        if matches!(
                            continuation.as_ref(),
                            ExpressionContinuation::CallDefault {
                                non_suspending: true,
                                ..
                            }
                        )
                );
                let (return_depth, return_type, defaults) = match self
                    .begin_prepared_expression_function(
                        function,
                        values,
                        span,
                        non_suspending_defaults,
                    ) {
                    Ok(call) => call,
                    Err(event) => {
                        let call = self.pending_expressions.last().and_then(|pending| {
                            let PendingExpression::Values { continuation, .. } = pending else {
                                return None;
                            };
                            let ExpressionContinuation::FrameInitializer {
                                call:
                                    FrameInitializationCall::Expression {
                                        stop_depth,
                                        return_type,
                                        ..
                                    },
                                ..
                            } = continuation.as_ref()
                            else {
                                return None;
                            };
                            Some((*stop_depth, *return_type))
                        });
                        let Some((return_depth, return_type)) = call else {
                            return Some(event);
                        };
                        pending.machine_mut().call = Some(ExpressionCall {
                            return_depth,
                            return_type,
                            span,
                        });
                        let insert_at = self.pending_expressions.len().saturating_sub(1);
                        self.pending_expressions.insert(insert_at, pending);
                        return Some(event);
                    }
                };
                let machine = pending.machine_mut();
                machine.call = Some(ExpressionCall {
                    return_depth,
                    return_type,
                    span,
                });
                self.pending_expressions.push(pending);
                self.start_prepared_defaults(
                    self.program
                        .function(function)
                        .map_or(0, |target| target.entry),
                    defaults,
                    span,
                )
            }
            Err(event) => {
                if matches!(&event, VmEvent::Fault { .. })
                    && let PendingExpression::Values { continuation, .. } = &mut pending
                    && let ExpressionContinuation::FrameInitializer { call, .. } =
                        continuation.as_mut()
                {
                    self.restore_temporary_state(call.take_temporary_state());
                }
                Some(event)
            }
        }
    }

    fn push_expression_host(&mut self, value: Value) -> Result<(), &'static str> {
        let Some(pending) = self.pending_expressions.last_mut() else {
            return Err("host response has no pending expression");
        };
        pending.machine_mut().push_value(value)
    }

    fn push_expression_host_or_fault(
        &mut self,
        value: Value,
        span: Span,
    ) -> Result<(), RuntimeFault> {
        self.push_expression_host(value)
            .map_err(|message| self.runtime_fault("E_EXPR_STATE", message, span))
    }

    fn binary(
        &self,
        op: BinaryOp,
        left: Value,
        right: Value,
        span: Span,
    ) -> Result<Value, VmEvent> {
        let integer = |value: bool| Value::Int(i64::from(value));
        let value = match op {
            BinaryOp::Add if matches!(left, Value::Text(_)) || matches!(right, Value::Text(_)) => {
                Value::Text(left.into_era_string().concat_owned(right.into_era_string()))
            }
            BinaryOp::Mul if matches!(left, Value::Text(_)) || matches!(right, Value::Text(_)) => {
                let (text, count) = if matches!(left, Value::Text(_)) {
                    (left.as_era_string(), right.as_int())
                } else {
                    (right.as_era_string(), left.as_int())
                };
                if !(0..10_000).contains(&count) {
                    return Err(self.fault(
                        "E_STRING_REPEAT",
                        "string repetition count must be in 0..10000",
                        span,
                    ));
                }
                let bytes = era_string_storage_bytes(&text).ok_or_else(|| {
                    self.fault("E_STRING_REPEAT", "string repetition size overflows", span)
                })?;
                if bytes
                    .checked_mul(count as usize)
                    .is_none_or(|bytes| bytes > MAX_STRING_RESULT_BYTES)
                {
                    return Err(self.fault(
                        "E_STRING_REPEAT",
                        "string repetition result exceeds the runtime limit",
                        span,
                    ));
                }
                Value::Text(text.repeat(count as usize))
            }
            BinaryOp::Equal => integer(left == right),
            BinaryOp::NotEqual => integer(left != right),
            BinaryOp::Less if matches!((&left, &right), (Value::Text(_), Value::Text(_))) => {
                integer(
                    left.as_era_string()
                        .cmp_utf16(&right.as_era_string())
                        .is_lt(),
                )
            }
            BinaryOp::LessEqual if matches!((&left, &right), (Value::Text(_), Value::Text(_))) => {
                integer(
                    !left
                        .as_era_string()
                        .cmp_utf16(&right.as_era_string())
                        .is_gt(),
                )
            }
            BinaryOp::Greater if matches!((&left, &right), (Value::Text(_), Value::Text(_))) => {
                integer(
                    left.as_era_string()
                        .cmp_utf16(&right.as_era_string())
                        .is_gt(),
                )
            }
            BinaryOp::GreaterEqual
                if matches!((&left, &right), (Value::Text(_), Value::Text(_))) =>
            {
                integer(
                    !left
                        .as_era_string()
                        .cmp_utf16(&right.as_era_string())
                        .is_lt(),
                )
            }
            BinaryOp::LogicalAnd => integer(left.truthy() && right.truthy()),
            BinaryOp::LogicalOr => integer(left.truthy() || right.truthy()),
            BinaryOp::LogicalXor => integer(left.truthy() != right.truthy()),
            BinaryOp::LogicalNand => integer(!(left.truthy() && right.truthy())),
            BinaryOp::LogicalNor => integer(!(left.truthy() || right.truthy())),
            op => Value::Int(self.binary_integer(op, left.as_int(), right.as_int(), span)?),
        };
        Ok(value)
    }

    fn binary_integer(
        &self,
        op: BinaryOp,
        left: i64,
        right: i64,
        span: Span,
    ) -> Result<i64, VmEvent> {
        Self::integer_operation(op, left, right)
            .map_err(|(code, message)| self.fault(code, message, span))
    }

    fn integer_operation(
        op: BinaryOp,
        left: i64,
        right: i64,
    ) -> Result<i64, (&'static str, &'static str)> {
        let truth = |value: bool| i64::from(value);
        match op {
            BinaryOp::Add => Ok(left.wrapping_add(right)),
            BinaryOp::Sub => Ok(left.wrapping_sub(right)),
            BinaryOp::Mul => Ok(left.wrapping_mul(right)),
            BinaryOp::Div if right == 0 => Err(("E_DIV_ZERO", "division by zero")),
            BinaryOp::Div if left == i64::MIN && right == -1 => {
                Err(("E_DIV_OVERFLOW", "signed integer division overflow"))
            }
            BinaryOp::Div => Ok(left.wrapping_div(right)),
            BinaryOp::Rem if right == 0 => Err(("E_DIV_ZERO", "remainder by zero")),
            BinaryOp::Rem if left == i64::MIN && right == -1 => {
                Err(("E_DIV_OVERFLOW", "signed integer remainder overflow"))
            }
            BinaryOp::Rem => Ok(left.wrapping_rem(right)),
            BinaryOp::Equal => Ok(truth(left == right)),
            BinaryOp::NotEqual => Ok(truth(left != right)),
            BinaryOp::Less => Ok(truth(left < right)),
            BinaryOp::LessEqual => Ok(truth(left <= right)),
            BinaryOp::Greater => Ok(truth(left > right)),
            BinaryOp::GreaterEqual => Ok(truth(left >= right)),
            BinaryOp::BitAnd => Ok(left & right),
            BinaryOp::BitOr => Ok(left | right),
            BinaryOp::BitXor => Ok(left ^ right),
            BinaryOp::ShiftLeft => Ok(left.wrapping_shl((right & 63) as u32)),
            BinaryOp::ShiftRight => Ok(left.wrapping_shr((right & 63) as u32)),
            BinaryOp::LogicalAnd => Ok(truth(left != 0 && right != 0)),
            BinaryOp::LogicalOr => Ok(truth(left != 0 || right != 0)),
            BinaryOp::LogicalXor => Ok(truth((left != 0) != (right != 0))),
            BinaryOp::LogicalNand => Ok(truth(!(left != 0 && right != 0))),
            BinaryOp::LogicalNor => Ok(truth(!(left != 0 || right != 0))),
        }
    }

    fn prepare_scheduled_arguments(
        &self,
        function: u32,
        arguments: &[Option<ExprCode>],
        span: Span,
    ) -> Result<(PreparedCallArguments, ExpressionArgumentJobs), VmEvent> {
        let Some(target) = self.program.function(function) else {
            return Err(self.fault("E_EXPR_CALL", "invalid expression function id", span));
        };
        if target.parameters.is_empty() {
            if !arguments.is_empty() {
                return Err(self.fault(
                    "E_CALL_ARG_COUNT",
                    "function received arguments but declares no parameters",
                    span,
                ));
            }
            return Ok(Default::default());
        }
        if arguments.len() > target.parameters.len() {
            return Err(self.fault(
                "E_CALL_ARG_COUNT",
                "function received more arguments than declared parameters",
                span,
            ));
        }
        let mut values: PreparedCallArguments =
            std::iter::repeat_n(None, target.parameters.len()).collect();
        let mut jobs = ExpressionArgumentJobs::new();
        for (index, parameter) in target.parameters.iter().enumerate() {
            let Some(layout) = self
                .program
                .variable_layouts
                .get(parameter.target.variable as usize)
            else {
                return Err(self.fault("E_CALL_ARG_TARGET", "invalid parameter variable", span));
            };
            if layout.reference {
                let Some(argument) = arguments.get(index).and_then(Option::as_ref) else {
                    return Err(self.fault(
                        "E_CALL_REF_REQUIRED",
                        "reference argument cannot be omitted",
                        span,
                    ));
                };
                let Some(variable) = reference_argument_variable(argument) else {
                    return Err(self.fault(
                        "E_CALL_REF_VARIABLE",
                        "reference argument must be an array variable",
                        span,
                    ));
                };
                let source = self.resolve_reference_checked(variable, span)?;
                let Some(source_layout) = self.resolved_layout(source) else {
                    return Err(self.fault(
                        "E_CALL_REF_SOURCE",
                        "reference source variable is invalid",
                        span,
                    ));
                };
                if source_layout.character
                    || source_layout.constant
                    || source_layout.computed != ComputedVariable::None
                    || source_layout.dimensions.is_empty()
                {
                    return Err(self.fault(
                        "E_CALL_REF_SOURCE",
                        "reference source must be a mutable non-character array",
                        span,
                    ));
                }
                if source_layout.value_type != layout.value_type
                    || source_layout.dimensions.len() != layout.dimensions.len()
                {
                    return Err(self.fault(
                        "E_CALL_REF_TYPE",
                        "reference source type or rank does not match its parameter",
                        span,
                    ));
                }
                values[index] = Some(PreparedCallArgument::Reference(source));
                continue;
            }
            if let Some(code) = arguments.get(index).and_then(Option::as_ref) {
                // A queued expression may change any later argument.
                if jobs.is_empty()
                    && let Some(value) = self.plain_argument(code, span)
                {
                    values[index] = Some(PreparedCallArgument::Value(value));
                    continue;
                }
                jobs.push(ExpressionArgumentJob {
                    index,
                    code: Some(code.clone()),
                });
            } else if parameter.default.is_some() {
                continue;
            } else if self
                .program
                .project_config
                .runtime_flag("CompatiFuncArgOptional")
            {
                values[index] = None;
            } else {
                return Err(self.fault(
                    "E_CALL_ARG_OPTIONAL",
                    "function argument cannot be omitted without CompatiFuncArgOptional",
                    span,
                ));
            }
        }
        Ok((values, jobs))
    }

    fn coerce_function_arguments(
        &self,
        parameters: &[brera_core::FunctionParameter],
        values: &mut [Option<PreparedCallArgument>],
        span: Span,
    ) -> Result<(), VmEvent> {
        for (parameter, value) in parameters.iter().zip(values) {
            let Some(PreparedCallArgument::Value(value)) = value.as_mut() else {
                continue;
            };
            let Some(layout) = self
                .program
                .variable_layouts
                .get(parameter.target.variable as usize)
            else {
                return Err(self.fault("E_CALL_ARG_TARGET", "invalid parameter variable", span));
            };
            self.coerce_function_argument(value, layout.value_type, span)?;
        }
        Ok(())
    }

    fn coerce_function_argument(
        &self,
        value: &mut Value,
        value_type: ValueType,
        span: Span,
    ) -> Result<(), VmEvent> {
        if value_type == ValueType::String && matches!(value, Value::Int(_)) {
            if !self
                .program
                .project_config
                .runtime_flag("CompatiFuncArgAutoConvert")
            {
                return Err(self.fault(
                    "E_CALL_ARG_TYPE",
                    "integer argument cannot be converted to string without CompatiFuncArgAutoConvert",
                    span,
                ));
            }
            *value = Value::String(value.as_string());
        } else if !matches!(
            (value_type, value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            return Err(self.fault(
                "E_CALL_ARG_TYPE",
                "function argument type does not match its parameter",
                span,
            ));
        }
        Ok(())
    }

    fn start_call(
        &mut self,
        function: u32,
        arguments: std::sync::Arc<[Option<ExprCode>]>,
        tail: bool,
        span: Span,
    ) -> Option<VmEvent> {
        if let Err(event) = self.validate_call_target(
            function,
            span,
            "E_EXPR_CALL",
            "invalid expression function id",
            CallTargetKind::Statement,
        ) {
            return Some(event);
        }
        let (prepared, mut jobs) =
            match self.prepare_scheduled_arguments(function, &arguments, span) {
                Ok(result) => result,
                Err(event) => return Some(event),
            };
        if jobs.is_empty() {
            return match self.enter_prepared_call(function, prepared, tail, span, false) {
                Ok(event) => event,
                Err(event) => Some(event),
            };
        }
        let expressions = jobs.iter_mut().filter_map(|job| job.code.take()).collect();
        self.start_values_expression(
            expressions,
            ExpressionContinuation::Call {
                function,
                jobs,
                prepared,
                tail,
            },
            span,
        )
    }

    fn bind_arguments(
        &mut self,
        function: u32,
        parameters: &[brera_core::FunctionParameter],
        values: PreparedCallArguments,
        span: Span,
    ) -> Result<(), VmEvent> {
        let plain = self.data.reference_bindings.is_empty()
            && self.data.reference_storage_bindings.is_empty();
        for (i, (parameter, value)) in parameters.iter().zip(values).enumerate() {
            match value {
                Some(PreparedCallArgument::Value(value)) => {
                    if plain && let Some(slots) = &self.metadata.parameter_slots[function as usize]
                    {
                        let slot = slots[i];
                        if slot.index.is_some()
                            && parameter.target.indices.is_empty()
                            && self.data.dense_variables[slot.id as usize].is_none()
                        {
                            self.set_internal_resolved(slot.id, Vec::new(), value);
                        } else {
                            self.write_slot(slot, value);
                        }
                    } else {
                        let (variable, indices) = self.eval_target(&parameter.target, span)?;
                        self.set_internal(variable, indices, value);
                    }
                }
                Some(PreparedCallArgument::Reference(target)) => {
                    self.data
                        .reference_bindings
                        .insert(parameter.target.variable, target);
                }
                None => {}
            }
        }
        Ok(())
    }

    fn call_defaults(
        &self,
        parameters: &[brera_core::FunctionParameter],
        values: &PreparedCallArguments,
        non_suspending: bool,
    ) -> Option<PreparedCallDefaults> {
        let jobs = parameters
            .iter()
            .zip(values)
            .filter(|(_, value)| value.is_none())
            .filter_map(|(parameter, _)| {
                parameter.default.as_ref().map(|code| DefaultArgumentJob {
                    target: parameter.target.clone(),
                    code: code.clone(),
                })
            })
            .collect::<Vec<_>>();
        (!jobs.is_empty()).then_some(PreparedCallDefaults {
            jobs,
            non_suspending,
        })
    }

    fn reference_storage_bindings_for_call(
        &self,
        function: u32,
        values: &PreparedCallArguments,
        frame_state: &[FrameVariableState],
    ) -> Vec<(VariableId, u64)> {
        let Some(parameters) = self
            .program
            .function(function)
            .map(|target| &target.parameters)
        else {
            return Vec::new();
        };
        parameters
            .iter()
            .zip(values)
            .filter_map(|(parameter, value)| {
                let Some(PreparedCallArgument::Reference(source)) = value else {
                    return None;
                };
                let storage = frame_state
                    .iter()
                    .find(|state| state.variable == *source)
                    .and_then(|state| state.storage.or(state.reference_storage))
                    .or_else(|| self.reference_storage_binding(*source));
                storage.map(|storage| (parameter.target.variable, storage))
            })
            .collect()
    }

    fn prepare_reference_storages(
        &mut self,
        function: u32,
        values: &PreparedCallArguments,
        frame_state: &mut [FrameVariableState],
    ) -> Result<(), VmEvent> {
        let Some(parameter_count) = self
            .program
            .function(function)
            .map(|target| target.parameters.len())
        else {
            return Ok(());
        };
        for value in values.iter().take(parameter_count) {
            let Some(PreparedCallArgument::Reference(source)) = value else {
                continue;
            };
            if self.reference_storage_binding(*source).is_some() {
                continue;
            }
            let dynamic = self
                .program
                .variable_layouts
                .get(*source as usize)
                .is_some_and(|layout| layout.dynamic);
            if !dynamic {
                continue;
            }
            let Some(state) = frame_state
                .iter_mut()
                .find(|state| state.variable == *source)
            else {
                continue;
            };
            self.move_reference_storage(state)?;
        }
        Ok(())
    }

    fn start_prepared_defaults(
        &mut self,
        entry: u32,
        defaults: Option<PreparedCallDefaults>,
        span: Span,
    ) -> Option<VmEvent> {
        self.pc = entry;
        let defaults = defaults?;
        let job = defaults.jobs.first()?;
        let pending_depth = self.pending_expressions.len();
        let event = self.start_values_expression(
            vec![job.code.clone()],
            ExpressionContinuation::CallDefault {
                entry,
                jobs: defaults.jobs,
                next: 1,
                non_suspending: defaults.non_suspending,
            },
            span,
        );
        event.or_else(|| (self.pending_expressions.len() > pending_depth).then_some(VmEvent::Yield))
    }

    fn bind_default_argument(
        &mut self,
        target: &VariableTarget,
        mut value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(layout) = self.program.variable_layouts.get(target.variable as usize) else {
            return Err(self.fault("E_CALL_ARG_TARGET", "invalid parameter variable", span));
        };
        self.coerce_function_argument(&mut value, layout.value_type, span)?;
        let (variable, indices) = self.eval_target(target, span)?;
        self.set_internal(variable, indices, value);
        Ok(())
    }

    fn enter_prepared_call(
        &mut self,
        function: u32,
        mut values: PreparedCallArguments,
        tail: bool,
        span: Span,
        non_suspending_defaults: bool,
    ) -> Result<Option<VmEvent>, VmEvent> {
        let target = self.validate_call_target(
            function,
            span,
            "E_CALL",
            "invalid function id",
            CallTargetKind::Statement,
        )?;
        let parameters = &target.parameters;
        if parameters.is_empty() && !values.is_empty() {
            return Err(self.fault(
                "E_CALL_ARG_COUNT",
                "function received arguments but declares no parameters",
                span,
            ));
        }
        self.coerce_function_arguments(parameters, &mut values, span)?;
        let reference_sources = values
            .iter()
            .filter_map(|value| match value {
                Some(PreparedCallArgument::Reference(source)) => Some(*source),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut frame_state = self.save_frame_state(self.current_function)?;
        let temporary_state = self.capture_reentered_temporaries(
            function,
            (!tail).then_some(self.current_function).flatten(),
            tail,
        );
        if !reference_sources.is_empty()
            && let Err(event) = self.prepare_reference_storages(function, &values, &mut frame_state)
        {
            self.restore_frame_state(frame_state);
            self.restore_temporary_state(temporary_state);
            return Err(event);
        }
        let tail_reference_sources = if tail {
            reference_sources
                .iter()
                .filter(|source| frame_state.iter().any(|state| state.variable == **source))
                .copied()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if !reference_sources.is_empty() {
            self.expose_frame_reference_sources(&mut frame_state, &reference_sources);
        }
        if tail {
            self.clear_frame_reference_bindings(self.current_function);
        }
        if self.frame_has_suspending_initializer(function) {
            let initialization = FrameInitializationCall::Statement {
                function,
                values: values.clone(),
                tail,
                span,
                non_suspending_defaults,
                frame_state: frame_state.clone(),
                temporary_state: temporary_state.clone(),
                reference_sources: reference_sources.clone(),
                tail_reference_sources: tail_reference_sources.clone(),
            };
            match self.reset_frame_variables_for_call(function, initialization) {
                Ok(Some(event)) => return Ok(Some(event)),
                Ok(None) => {}
                Err(event) => {
                    self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
                    self.restore_frame_state(frame_state);
                    self.restore_temporary_state(temporary_state);
                    return Err(event);
                }
            }
        } else if let Err(event) = self.reset_frame_variables(Some(function)) {
            self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
            self.restore_frame_state(frame_state);
            self.restore_temporary_state(temporary_state);
            return Err(event);
        }
        self.finish_prepared_statement_call(
            function,
            values,
            tail,
            span,
            non_suspending_defaults,
            frame_state,
            temporary_state,
            reference_sources,
            tail_reference_sources,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_prepared_statement_call(
        &mut self,
        function: u32,
        values: PreparedCallArguments,
        tail: bool,
        span: Span,
        non_suspending_defaults: bool,
        mut frame_state: Vec<FrameVariableState>,
        temporary_state: Vec<FrameVariableState>,
        reference_sources: Vec<VariableId>,
        tail_reference_sources: Vec<VariableId>,
    ) -> Result<Option<VmEvent>, VmEvent> {
        let program = self.program.clone();
        let target = program
            .function(function)
            .ok_or_else(|| self.fault("E_CALL", "invalid function id", span))?;
        let entry = target.entry;
        let parameters = &target.parameters;
        let storage_bindings = if reference_sources.is_empty() {
            Vec::new()
        } else {
            self.reference_storage_bindings_for_call(function, &values, &frame_state)
        };
        let defaults = self.call_defaults(parameters, &values, non_suspending_defaults);
        if let Err(event) = self.bind_arguments(function, parameters, values, span) {
            self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
            self.restore_frame_state(frame_state);
            self.restore_temporary_state(temporary_state);
            return Err(event);
        }
        if !tail {
            self.call_stack.push(CallFrame {
                return_pc: self.pc,
                function: self.current_function,
                frame_state,
                temporary_state,
                tail_reference_sources: Vec::new(),
                event_dispatch: false,
                event_single: false,
                dispatch_remaining: Vec::new(),
                dispatch_terminal: false,
                expression_return_type: None,
            });
        } else {
            if self.call_stack.is_empty() {
                self.call_stack.push(CallFrame {
                    return_pc: 0,
                    function: None,
                    frame_state: Vec::new(),
                    temporary_state: Vec::new(),
                    tail_reference_sources: Vec::new(),
                    event_dispatch: false,
                    event_single: false,
                    dispatch_remaining: Vec::new(),
                    dispatch_terminal: true,
                    expression_return_type: None,
                });
            }
            let owner = self
                .call_stack
                .last_mut()
                .expect("tail calls have a terminal owner frame");
            owner.temporary_state.extend(temporary_state);
            for source in tail_reference_sources {
                if !owner.tail_reference_sources.contains(&source) {
                    owner.tail_reference_sources.push(source);
                }
            }
        }
        for (variable, storage) in storage_bindings {
            self.bind_reference_storage(variable, storage);
        }
        self.set_current_function(Some(function));
        let event = self.start_prepared_defaults(entry, defaults, span);
        if tail {
            self.prune_reference_storages();
        }
        Ok(event)
    }

    fn begin_prepared_expression_function(
        &mut self,
        function: u32,
        mut values: PreparedCallArguments,
        span: Span,
        non_suspending_defaults: bool,
    ) -> Result<(usize, ValueType, Option<PreparedCallDefaults>), VmEvent> {
        self.validate_expression_call_target(function, span)?;
        let Some(target) = self.program.function(function) else {
            return Err(self.fault("E_EXPR_CALL", "invalid expression function id", span));
        };
        let return_type = target.return_type;
        let parameters = &target.parameters;
        let Some(return_type) = return_type else {
            return Err(self.fault(
                "E_EXPR_CALL_KIND",
                "statement function used in an expression",
                span,
            ));
        };
        if parameters.is_empty() && !values.is_empty() {
            return Err(self.fault(
                "E_CALL_ARG_COUNT",
                "function received arguments but declares no parameters",
                span,
            ));
        }
        self.coerce_function_arguments(parameters, &mut values, span)?;
        let reference_sources = values
            .iter()
            .filter_map(|value| match value {
                Some(PreparedCallArgument::Reference(source)) => Some(*source),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut frame_state = self.save_frame_state(self.current_function)?;
        let temporary_state =
            self.capture_reentered_temporaries(function, self.current_function, false);
        if !reference_sources.is_empty() {
            if let Err(event) = self.prepare_reference_storages(function, &values, &mut frame_state)
            {
                self.restore_frame_state(frame_state);
                self.restore_temporary_state(temporary_state);
                return Err(event);
            }
            self.expose_frame_reference_sources(&mut frame_state, &reference_sources);
        }
        let stop_depth = self.call_stack.len();
        if self.frame_has_suspending_initializer(function) {
            let initialization = FrameInitializationCall::Expression {
                function,
                values: values.clone(),
                span,
                return_type,
                stop_depth,
                non_suspending_defaults,
                resume_after_host: false,
                frame_state: frame_state.clone(),
                temporary_state: temporary_state.clone(),
                reference_sources: reference_sources.clone(),
            };
            match self.reset_frame_variables_for_call(function, initialization) {
                Ok(Some(event)) => {
                    if let Some(result) = self.completed_expression_frame_call.take() {
                        return Ok(result);
                    }
                    return Err(event);
                }
                Ok(None) => {}
                Err(event) => {
                    self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
                    self.restore_frame_state(frame_state);
                    self.restore_temporary_state(temporary_state);
                    return Err(event);
                }
            }
        } else if let Err(event) = self.reset_frame_variables(Some(function)) {
            self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
            self.restore_frame_state(frame_state);
            self.restore_temporary_state(temporary_state);
            return Err(event);
        }
        self.finish_prepared_expression_call(
            function,
            values,
            span,
            return_type,
            stop_depth,
            non_suspending_defaults,
            frame_state,
            temporary_state,
            reference_sources,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_prepared_expression_call(
        &mut self,
        function: u32,
        values: PreparedCallArguments,
        span: Span,
        return_type: ValueType,
        stop_depth: usize,
        non_suspending_defaults: bool,
        mut frame_state: Vec<FrameVariableState>,
        temporary_state: Vec<FrameVariableState>,
        reference_sources: Vec<VariableId>,
    ) -> Result<(usize, ValueType, Option<PreparedCallDefaults>), VmEvent> {
        let program = self.program.clone();
        let target = program
            .function(function)
            .ok_or_else(|| self.fault("E_EXPR_CALL", "invalid function id", span))?;
        let parameters = &target.parameters;
        let storage_bindings = if reference_sources.is_empty() {
            Vec::new()
        } else {
            self.reference_storage_bindings_for_call(function, &values, &frame_state)
        };
        let defaults = self.call_defaults(parameters, &values, non_suspending_defaults);
        if let Err(event) = self.bind_arguments(function, parameters, values, span) {
            self.capture_frame_reference_sources(&mut frame_state, &reference_sources);
            self.restore_frame_state(frame_state);
            self.restore_temporary_state(temporary_state);
            return Err(event);
        }
        self.call_stack.push(CallFrame {
            return_pc: self.pc,
            function: self.current_function,
            frame_state,
            temporary_state,
            tail_reference_sources: Vec::new(),
            event_dispatch: false,
            event_single: false,
            dispatch_remaining: Vec::new(),
            dispatch_terminal: false,
            expression_return_type: Some(return_type),
        });
        for (variable, storage) in storage_bindings {
            self.bind_reference_storage(variable, storage);
        }
        self.set_current_function(Some(function));
        Ok((stop_depth, return_type, defaults))
    }

    pub(super) fn validate_expression_call_target(
        &self,
        function: u32,
        span: Span,
    ) -> Result<(), VmEvent> {
        let target = self.validate_call_target(
            function,
            span,
            "E_EXPR_CALL",
            "invalid expression function id",
            CallTargetKind::Expression,
        )?;
        if target.return_type.is_none() {
            return Err(self.fault(
                "E_EXPR_CALL_KIND",
                "statement function used in an expression",
                span,
            ));
        }
        Ok(())
    }

    fn validate_call_target(
        &self,
        function: u32,
        span: Span,
        invalid_code: &'static str,
        invalid_message: &'static str,
        kind: CallTargetKind,
    ) -> Result<&brera_core::Function, VmEvent> {
        let Some(target) = self.program.function(function) else {
            return Err(self.fault(invalid_code, invalid_message, span));
        };
        if !target.callable {
            let skipped = self.skipped_function(if target.source_name.is_empty() {
                &target.name
            } else {
                &target.source_name
            });
            return Err(self.fault(
                if skipped {
                    "E_CALL_SKIPPED"
                } else {
                    "E_CALL_TARGET"
                },
                &if skipped {
                    match kind {
                        CallTargetKind::Statement => {
                            format!("function {} was skipped during compilation", target.name)
                        }
                        CallTargetKind::Expression => {
                            format!(
                                "function {} was excluded after a compile error",
                                target.name
                            )
                        }
                    }
                } else {
                    format!("unknown function {}", target.name)
                },
                span,
            ));
        }
        if target.event
            && (matches!(kind, CallTargetKind::Expression)
                || !self.program.project_config.runtime_flag("CompatiCallEvent"))
        {
            return Err(self.fault("E_CALL_EVENT", "CALL cannot target an event function", span));
        }
        Ok(target)
    }

    fn expression_result(&self, return_type: ValueType, span: Span) -> Result<Value, VmEvent> {
        let result = self.function_result.clone();
        if matches!(
            (return_type, &result),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            Ok(result)
        } else {
            Err(self.fault(
                "E_RETURNF_TYPE",
                "expression function returned the wrong value type",
                span,
            ))
        }
    }

    #[cfg(test)]
    fn encode_unicode_command(&mut self, value: &str, span: Span) -> Result<(), VmEvent> {
        self.encode_unicode_units(value.encode_utf16().collect(), span)
    }

    fn encode_unicode_era_string(
        &mut self,
        value: &brera_core::EraString,
        span: Span,
    ) -> Result<(), VmEvent> {
        self.encode_unicode_units(value.to_utf16(), span)
    }

    fn encode_unicode_units(&mut self, units: Vec<u16>, span: Span) -> Result<(), VmEvent> {
        let result = self
            .variable_ids
            .get("RESULT")
            .copied()
            .ok_or_else(|| self.fault("E_ENCODETOUNI_RESULT", "RESULT is unavailable", span))?;
        let capacity = self
            .program
            .variable_layouts
            .get(result as usize)
            .and_then(|layout| layout.dimensions.first())
            .copied()
            .unwrap_or_default() as usize;
        if units.len() >= capacity {
            return Err(self.fault(
                "E_ENCODETOUNI_LENGTH",
                "ENCODETOUNI input does not fit in RESULT",
                span,
            ));
        }
        let mut values = Vec::with_capacity(units.len() + 1);
        values.push(Value::Int(units.len() as i64));
        for (position, &unit) in units.iter().enumerate() {
            let codepoint = if (0xd800..=0xdbff).contains(&unit) {
                let Some(&low) = units.get(position + 1) else {
                    return Err(self.fault(
                        "E_ENCODETOUNI_POSITION",
                        "high surrogate is not followed by a low surrogate",
                        span,
                    ));
                };
                if !(0xdc00..=0xdfff).contains(&low) {
                    return Err(self.fault(
                        "E_ENCODETOUNI_POSITION",
                        "high surrogate is not followed by a low surrogate",
                        span,
                    ));
                }
                i64::from(0x1_0000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(low) - 0xdc00))
            } else if (0xdc00..=0xdfff).contains(&unit) {
                return Err(self.fault(
                    "E_ENCODETOUNI_POSITION",
                    "UTF-16 position points to a low surrogate",
                    span,
                ));
            } else {
                i64::from(unit)
            };
            values.push(Value::Int(codepoint));
        }
        self.set_return_results(values);
        Ok(())
    }

    fn set_return_results(&mut self, values: Vec<Value>) {
        let Some(result) = self.variable_ids.get("RESULT").copied() else {
            return;
        };
        self.result = values.first().map_or(0, Value::as_int);
        for (index, value) in values.into_iter().enumerate() {
            self.set_internal(result, vec![index as i64], Value::Int(value.as_int()));
        }
    }

    fn flush_or(&mut self, event: VmEvent) -> VmEvent {
        if matches!(event, VmEvent::Fault { .. }) {
            self.halted = true;
            self.pending_expressions.clear();
            self.host_wait = None;
            self.prune_data_table_row_captures();
        }
        if matches!(event, VmEvent::Fault { .. }) || !self.pending_expressions.is_empty() {
            self.prune_retired_receivers();
        }
        if self.output.is_empty() {
            event
        } else {
            if matches!(
                event,
                VmEvent::Fault { .. } | VmEvent::HostRequest { .. } | VmEvent::Quit { .. }
            ) {
                self.pending_event = Some(event);
            }
            self.line_count = self.output.projected_line_count(self.line_count);
            VmEvent::OutputBatch {
                ops: self.output.take(),
            }
        }
    }

    fn fault(&self, code: &str, message: &str, span: Span) -> VmEvent {
        VmEvent::Fault {
            fault: self.runtime_fault(code, message, span),
        }
    }

    fn runtime_fault(&self, code: &str, message: &str, span: Span) -> RuntimeFault {
        let frames = self.inspect_frames();
        RuntimeFault {
            code: code.into(),
            message: message.into(),
            span,
            function: frames
                .first()
                .map(|(function, _)| function.clone().into_boxed_str()),
            frames: frames.into_boxed_slice(),
            variable: None,
            indices: Box::new([]),
        }
    }

    fn indexed_fault(
        &self,
        code: &str,
        message: &str,
        span: Span,
        variable: VariableId,
        indices: &[i64],
    ) -> VmEvent {
        let mut fault = self.runtime_fault(code, message, span);
        fault.variable = self
            .program
            .variables
            .get(variable as usize)
            .cloned()
            .map(String::into_boxed_str);
        fault.indices = indices.into();
        VmEvent::Fault { fault }
    }
}

fn reference_argument_variable(argument: &ExprCode) -> Option<VariableId> {
    match argument.as_slice() {
        [ExprOp::Load(variable)] => Some(*variable),
        [ExprOp::LoadIndexed(expression)] => Some(expression.variable),
        _ => None,
    }
}

fn default_value(layout: &brera_core::VariableLayout) -> Value {
    match layout.value_type {
        brera_core::ValueType::Integer => Value::Int(layout.default_int),
        brera_core::ValueType::String => Value::String(String::new()),
    }
}

fn era_string_storage_bytes(value: &brera_core::EraString) -> Option<usize> {
    match value {
        brera_core::EraString::Utf8(value) => Some(value.len()),
        brera_core::EraString::Utf16(value) => value.len().checked_mul(std::mem::size_of::<u16>()),
    }
}

fn gamebase_version_text(version: i64) -> String {
    let remainder = version % 1_000;
    if remainder % 10 == 0 {
        format!("{}.{:02}", version / 1_000, remainder / 10)
    } else {
        format!("{}.{remainder:03}", version / 1_000)
    }
}

fn reference_binding_valid(program: &Program, variable: VariableId, target: VariableId) -> bool {
    let Some(reference) = program.variable_layouts.get(variable as usize) else {
        return false;
    };
    let Some(target) = program.variable_layouts.get(target as usize) else {
        return false;
    };
    reference.reference
        && !target.reference
        && !target.character
        && !target.constant
        && target.computed == ComputedVariable::None
        && !target.dimensions.is_empty()
        && reference.value_type == target.value_type
        && reference.dimensions.len() == target.dimensions.len()
}

fn function_ids(program: &Program) -> NameMap<String, u32> {
    program.callable_function_ids().collect()
}

fn instruction_builtin_sites(program: &Program) -> Vec<Option<NonZeroU16>> {
    const { assert!(BUILTINS.len() <= u16::MAX as usize) };
    let mut sites = vec![None; program.code.len()];
    for &(pc, builtin) in &program.builtin_sites {
        if let Some(site) = sites.get_mut(pc as usize) {
            *site = builtin
                .checked_add(1)
                .and_then(|id| u16::try_from(id).ok())
                .and_then(NonZeroU16::new);
        }
    }
    sites
}

fn planned_dense_lengths(program: &Program) -> Vec<Option<usize>> {
    let mut dense_entries = 0_usize;
    program
        .variable_layouts
        .iter()
        .map(|layout| {
            if layout.forbidden
                || layout.character
                || layout.reference
                || layout.dimensions.is_empty()
            {
                return None;
            }
            let length = layout
                .dimensions
                .iter()
                .try_fold(1_usize, |size, value| size.checked_mul(*value as usize))?;
            if length > MAX_EAGER_DENSE_ENTRIES.saturating_sub(dense_entries) {
                return None;
            }
            dense_entries += length;
            Some(length)
        })
        .collect()
}

fn character_template_names(program: &Program) -> impl Iterator<Item = (&str, i64)> {
    program
        .character_templates
        .iter()
        .flat_map(move |template| {
            ["NAME", "CALLNAME", "NICKNAME", "MASTERNAME"]
                .into_iter()
                .filter_map(move |field| {
                    let value = template.values.iter().rev().find(|value| {
                        value.indices.is_empty()
                            && program
                                .variables
                                .get(value.variable as usize)
                                .is_some_and(|name| name == field)
                    })?;
                    let InitialValue::String(value) = &value.value else {
                        return None;
                    };
                    (!value.is_empty()).then_some((value.as_str(), template.no))
                })
        })
}

fn dynamic_compiler_context(program: &Arc<Program>) -> (Interner, Interner, ResolvedIndexNames) {
    let variables = Interner::from_program_variables(program.clone());
    let strings = Interner::from_program(program.clone());
    let mut index_names = ResolvedIndexNames::default();
    for entry in &program.index_names {
        index_names
            .entry((entry.variable, entry.dimension as usize))
            .or_default()
            .entry(entry.name.clone())
            .or_insert(entry.index);
    }
    if let Some(variable) = program.variables.iter().position(|name| name == "RELATION") {
        let names = index_names.entry((variable as VariableId, 1)).or_default();
        let mut aliases = HashMap::<&str, i64>::new();
        for (name, index) in character_template_names(program) {
            aliases
                .entry(name)
                .and_modify(|current| *current = (*current).min(index))
                .or_insert(index);
        }
        for (name, index) in aliases {
            names.entry(name.to_owned()).or_insert(index);
        }
    }
    (variables, strings, index_names)
}

fn function_variable_caches(
    program: &Program,
    variable_ids: &VariableIds,
) -> FunctionVariableCaches {
    let frame_globals = ["ARG", "ARGS", "LOCAL", "LOCALS"]
        .into_iter()
        .filter_map(|name| variable_ids.get(name).copied())
        .collect::<Vec<_>>();
    let frame_variables: Vec<Vec<VariableId>> = program
        .functions
        .iter()
        .map(|function| {
            let mut variables = frame_globals.clone();
            variables.extend(function.local_variables.iter().copied().filter(|variable| {
                program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| layout.dynamic || layout.reference)
            }));
            variables
        })
        .collect();
    let initializers = |variables: &[VariableId]| {
        variables
            .iter()
            .copied()
            .filter(|variable| {
                program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| !layout.reference && !layout.initial_values.is_empty())
            })
            .collect()
    };
    let global_initializers = initializers(&frame_globals);
    let function_initializers = frame_variables
        .iter()
        .map(|variables| initializers(variables))
        .collect();
    (
        frame_globals,
        frame_variables,
        global_initializers,
        function_initializers,
    )
}

fn character_template_indices(
    program: &Program,
) -> (HashMap<(i64, bool), usize>, HashMap<i64, usize>) {
    let mut by_no = HashMap::with_capacity(program.character_templates.len());
    let mut by_csv_no = HashMap::with_capacity(program.character_templates.len());
    for (index, template) in program.character_templates.iter().enumerate() {
        by_no
            .entry((template.no, template.special))
            .or_insert(index);
        by_csv_no.entry(template.csv_no).or_insert(index);
    }
    (by_no, by_csv_no)
}

fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Text(left), Value::Text(right)) => match (left.as_str(), right.as_str()) {
            (Some(left), Some(right)) => root_collator().compare(left, right),
            _ => root_collator().compare_utf16(&left.to_utf16(), &right.to_utf16()),
        },
        _ => left.as_int().cmp(&right.as_int()),
    }
}

fn root_collator() -> &'static CollatorBorrowed<'static> {
    static COLLATOR: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    COLLATOR.get_or_init(|| {
        Collator::try_new(CollatorPreferences::default(), CollatorOptions::default())
            .expect("ICU root collation data must be available")
    })
}

fn outer_index_count(source: &str) -> usize {
    let mut depth = 0_u32;
    let mut quote = None;
    let mut escaped = false;
    source
        .chars()
        .filter(|&character| {
            if let Some(delimiter) = quote {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == delimiter {
                    quote = None;
                }
                return false;
            }
            match character {
                '"' | '\'' => quote = Some(character),
                '(' => depth = depth.saturating_add(1),
                ')' => depth = depth.saturating_sub(1),
                ':' if depth == 0 => return true,
                _ => {}
            }
            false
        })
        .count()
}

fn array_sort_terminator(value: &Value) -> bool {
    match value {
        Value::Int(value) => *value == 0,
        Value::Text(value) => value.is_empty(),
        Value::Empty => true,
    }
}

fn is_skippable_instruction(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Print { .. }
            | Instruction::PrintValues { .. }
            | Instruction::PrintSingle { .. }
            | Instruction::PrintData { .. }
            | Instruction::PrintButton { .. }
            | Instruction::HtmlPrint { .. }
            | Instruction::HtmlPrintIsland { .. }
            | Instruction::PrintImage { .. }
            | Instruction::PrintShape { .. }
            | Instruction::PrintStatus { .. }
            | Instruction::ReuseLine { .. }
            | Instruction::Wait { .. }
            | Instruction::TimedWait { .. }
            | Instruction::ClearLine { .. }
            | Instruction::DrawLine { .. }
    )
}

#[cfg(test)]
#[path = "vm/tests.rs"]
mod tests;
