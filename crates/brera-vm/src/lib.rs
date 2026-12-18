#![forbid(unsafe_code)]

mod character_store;
mod config;
mod data_table;
mod data_table_query;
mod data_table_xml;
mod event;
mod font_widths;
mod html;
mod input;
mod output;
mod pure_builtin;
mod rng;
mod save;
mod store;
mod string_map;
mod text;
mod value;
mod vm;
mod xml_arena;
mod xml_document;
mod xml_mutation;
mod xml_query;
mod xml_tree;
mod xpath;

pub const MAX_CHARACTERS: usize = 100_000;

pub use event::{
    DebugPauseReason, HostRequest, HostResponse, HtmlLayoutOperation, InputKind, OutputOp,
    RuntimeFault, VmEvent,
};
pub use input::{InputWait, MouseInput, PrimitiveInput};
pub use output::OutputSnapshot;
pub use rng::Sfmt19937;
pub use save::{
    LegacyIntRow, LegacySaveField, LegacySaveLayout, MAX_SAVE_ARRAY_ALLOCATION_BYTES,
    MAX_SAVE_ARRAY_ELEMENTS, MAX_SAVE_ARRAY_STORED_VALUES, MAX_SAVE_ARRAY_TOTAL_ELEMENTS,
    MAX_SAVE_DEFAULT_RANGE_WORK, SaveDocument, SaveEntry, SaveError, SavePayload,
    SparseIntDefaultRange, SparseStringDefaultRange, save_array_length, valid_legacy_int_rows,
    valid_save_array,
};
pub use value::Value;
pub use vm::{
    ApproximationEvent, AsyncTask, AsyncTaskEvent, CallFrame, ContinuationCompatibility,
    DebugBreakpoint, DebugBreakpointResolution, DebugCommand, ExecutionSummary, ExpressionMachine,
    FrameVariableState, HostContinuation, HostInitialValue, HostWait, HotReloadError,
    PendingExpression, RuntimeStringBase, SNAPSHOT_VERSION, SnapshotError, SparseDefault, Vm,
    VmSnapshot,
};
