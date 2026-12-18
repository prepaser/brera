use super::{
    DataTable, ExpressionContinuation, ExpressionMachine, FlowInputState, IndexedValue,
    TooltipState,
};
use brera_core::{
    AudioCommand, BundleVariable, CharacterTemplate, CompatibilityProfile, ExprCode, ExprOp,
    ExtendedDataConfig, GraphicsCommand, IndexName, InitialValue, ProgramBundle, ProgramSource,
    ProjectConfig, Span, builtin_id, compile_bundle,
};

use crate::{
    DebugBreakpoint, DebugBreakpointResolution, DebugCommand, DebugPauseReason, HostRequest,
    HostResponse, HotReloadError, MouseInput, OutputOp, PendingExpression, RuntimeFault,
    SNAPSHOT_VERSION, SaveEntry, SaveError, SavePayload, SnapshotError, Value, Vm, VmEvent,
};

use crate::string_map::StringMap;

pub(super) use super::{
    MAX_DYNAMIC_RUNTIME_STRINGS, MAX_HOTKEY_STATE_VALUES, MAX_TEXT_WIDTH, RuntimePhase,
    TrainControl, persistence,
};

#[path = "tests/character.rs"]
mod character;
#[path = "tests/collection.rs"]
mod collection;
#[path = "tests/compat_temporary.rs"]
mod compat_temporary;
#[path = "tests/data_dispatch.rs"]
mod data_dispatch;
#[path = "tests/debugger.rs"]
mod debugger;
#[path = "tests/dynamic.rs"]
mod dynamic;
#[path = "tests/enumeration.rs"]
mod enumeration;
#[path = "tests/expression.rs"]
mod expression;
#[path = "tests/fast_paths.rs"]
mod fast_paths;
#[path = "tests/frame.rs"]
mod frame;
#[path = "tests/graphics_guard.rs"]
mod graphics_guard;
#[path = "tests/graphics_identity.rs"]
mod graphics_identity;
#[path = "tests/host.rs"]
mod host;
#[path = "tests/hot_reload_mapping.rs"]
mod hot_reload_mapping;
#[path = "tests/metadata.rs"]
mod metadata;
#[path = "tests/quick_compatibility.rs"]
mod quick_compatibility;
#[path = "tests/receiver_snapshot.rs"]
mod receiver_snapshot;
#[path = "tests/reset_defaults.rs"]
mod reset_defaults;
#[path = "tests/snapshot.rs"]
mod snapshot;
#[path = "tests/support.rs"]
mod support;
#[path = "tests/system.rs"]
mod system;
#[path = "tests/task_translation.rs"]
mod task_translation;
#[path = "tests/translation.rs"]
mod translation;
#[path = "tests/xml.rs"]
mod xml;

use support::*;
