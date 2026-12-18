use super::*;

fn is_zero(value: &u64) -> bool {
    *value == 0
}

pub(super) const MAX_TRANSLATION_HISTORY: usize = 19;
pub(super) const MAX_TRANSLATION_MEMORY_BYTES: usize = 256 * 1024;
pub(super) const MAX_TRANSLATION_ENTRY_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TranslationMemoryState {
    #[serde(default)]
    pub(super) recent: Vec<RecentTranslation>,
    #[serde(default)]
    pub(super) last_ret: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecentTranslation {
    pub(super) original: String,
    pub(super) table: brera_core::TranslationTable,
}

impl TranslationMemoryState {
    pub(super) fn is_valid(&self) -> bool {
        self.recent.len() <= MAX_TRANSLATION_HISTORY
            && self
                .recent
                .iter()
                .all(|entry| entry.original.len() <= MAX_TRANSLATION_ENTRY_BYTES)
            && self
                .last_ret
                .as_ref()
                .is_none_or(|value| value.len() <= MAX_TRANSLATION_ENTRY_BYTES)
            && self.byte_len() <= MAX_TRANSLATION_MEMORY_BYTES
    }

    fn byte_len(&self) -> usize {
        self.recent
            .iter()
            .fold(0_usize, |size, entry| {
                size.saturating_add(entry.original.len())
            })
            .saturating_add(self.last_ret.as_ref().map_or(0, String::len))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuntimePhase {
    #[default]
    Title,
    Normal,
    Shop,
    Train,
    Ablup,
    Loading,
}

impl RuntimePhase {
    pub(super) const fn can_save(self) -> bool {
        matches!(self, Self::Normal | Self::Shop)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowInputState {
    pub default_integer: i64,
    pub enabled: bool,
    pub allow_skip: bool,
    pub force_skip: bool,
    pub default_string: EraString,
    pub string_mode: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RuntimeStringBase {
    pub len: u32,
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInitialValue {
    pub variable: VariableId,
    pub value: InitialValue,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TooltipState {
    pub custom: bool,
    pub image: bool,
    pub foreground: u32,
    pub background: u32,
    pub delay: u32,
    pub duration: u32,
    pub font: String,
    pub font_size: i64,
    pub format: i32,
}

impl Default for TooltipState {
    fn default() -> Self {
        Self {
            custom: false,
            image: false,
            foreground: 0,
            background: 0xffffe1,
            delay: 500,
            duration: 0,
            font: String::new(),
            font_size: 16,
            format: 0,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PendingBegin {
    pub function: Option<u32>,
    pub phase: SystemPhase,
    pub shop_auto_save: bool,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmSnapshot {
    pub version: u32,
    pub program_id: u64,
    pub continuation_compatibility: ContinuationCompatibility,
    pub host_initial_values: Vec<HostInitialValue>,
    pub pc: u32,
    pub current_function: Option<u32>,
    pub variables: Vec<Value>,
    pub dense_variables: Vec<Option<Vec<Value>>>,
    pub indexed_variables: Vec<IndexedValue>,
    pub sparse_defaults: Vec<SparseDefault>,
    pub reference_bindings: Vec<ReferenceBinding>,
    pub reference_storage_bindings: Vec<ReferenceStorageBinding>,
    pub reference_storages: Vec<ReferenceStorage>,
    pub call_stack: Vec<CallFrame>,
    pub rng: Sfmt19937,
    pub output: OutputSnapshot,
    pub pending_event: Option<VmEvent>,
    pub pending_expressions: Vec<PendingExpression>,
    pub runtime_strings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_string_base: Option<RuntimeStringBase>,
    pub waiting: Option<InputWait>,
    pub input_generation: u64,
    pub system_input: bool,
    pub host_wait: Option<HostWait>,
    pub pending_sprite_generation: Option<u64>,
    pub host_generation: u64,
    pub save_game: Option<SaveGameTask>,
    pub default_title: Option<DefaultTitleStage>,
    pub system_phase: RuntimePhase,
    pub shop_task: Option<ShopTask>,
    pub ablup_task: Option<AblupTask>,
    pub train_control: TrainControl,
    pub train_task: Option<TrainTask>,
    pub halted: bool,
    pub result: i64,
    pub function_result: Value,
    pub skip_display: bool,
    pub message_skip: bool,
    pub macro_message_skip: bool,
    pub macro_message_skip_stop_pending: bool,
    pub animation_interval_ms: u16,
    pub no_skip_depth: u32,
    pub alignment: String,
    pub kana_mode: u8,
    pub font_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_explicit: Option<bool>,
    pub font_style: u8,
    pub foreground_color: u32,
    pub background_color: u32,
    pub tooltip: TooltipState,
    pub flow_input: FlowInputState,
    pub hotkey_state: Option<Vec<i64>>,
    pub line_count: i64,
    pub is_timeout: bool,
    pub character_count: u32,
    pub string_maps: StringMaps,
    pub string_map_generations: IndexMap<EraString, u64>,
    pub string_map_next_generation: u64,
    pub retired_string_maps: IndexMap<u64, StringMap>,
    pub xml_documents: XmlDocuments,
    pub xml_document_ids: XmlDocumentIds,
    pub xml_document_next_id: u64,
    pub xml_retired_documents: XmlRetiredDocuments,
    pub xml_arenas: BTreeMap<u64, XmlArena>,
    pub data_tables: DataTables,
    pub data_table_generations: IndexMap<EraString, u64>,
    pub data_table_next_generation: u64,
    pub retired_data_tables: IndexMap<u64, DataTable>,
    pub(super) translation_memory: TranslationMemoryState,
    pub approximations: Vec<ApproximationEvent>,
    pub executed_functions: Vec<bool>,
    pub executed_builtins: Vec<bool>,
    pub startup_output_pending: bool,
    pub startup_phase: bool,
    pub startup_report_line_count: i64,
    pub(super) pending_begin: Option<PendingBegin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) data_table_row_captures: BTreeMap<u64, DataTableRowCapture>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) next_data_table_row_capture: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceStorageBinding {
    pub variable: VariableId,
    pub storage: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceStorage {
    pub id: u64,
    pub state: super::FrameVariableState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostWait {
    pub id: u64,
    pub request: HostRequest,
    pub continuation: HostContinuation,
    pub span: Span,
}

impl HostWait {
    pub(super) fn event(&self) -> VmEvent {
        VmEvent::HostRequest {
            id: self.id,
            request: self.request.clone(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveGameTask {
    pub save: bool,
    pub slots: Vec<SaveSlot>,
    pub next_slot: u32,
    pub page: u32,
    pub selected: Option<u32>,
    pub stage: SaveGameStage,
    pub caller_depth: usize,
    pub opening: bool,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveSlot {
    Unloaded,
    Missing,
    Available { status: i64, message: String },
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DefaultTitleStage {
    Render,
    Select,
    CustomLoad,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveGameStage {
    ReadSlots,
    Render,
    Select,
    Overwrite,
    Clock,
    SaveInfo,
    Write,
}
