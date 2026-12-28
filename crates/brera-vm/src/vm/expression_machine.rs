use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use super::{
    AudioCommand, BackgroundImageCommand, BinaryOp, BitOperation, CharacterOperation, ExprCode,
    ExpressionSink, GraphicsCommand, Span, StatusPrint, TooltipCommand, Value, ValueType,
    VariableId, VariableTarget, VmEvent,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ExpressionContinuation {
    Print {
        newline: bool,
        kana: bool,
        default_color: bool,
    },
    PrintSingle {
        kana: bool,
        default_color: bool,
    },
    PrintButton {
        column: Option<bool>,
    },
    HtmlPrint {
        to_buffer: bool,
    },
    HtmlPrintIsland,
    PrintImage {
        pixels: Vec<bool>,
    },
    PrintShape {
        kind: brera_core::PrintShape,
        pixels: Vec<bool>,
    },
    PrintStatus {
        kind: StatusPrint,
    },
    PrintData {
        #[serde(default)]
        expressions: Vec<ExprCode>,
        #[serde(default)]
        next: usize,
        newline: bool,
        wait: bool,
        kana: bool,
        default_color: bool,
    },
    PrintDataTarget {
        variable: VariableId,
        selected: i64,
        expressions: Vec<ExprCode>,
        newline: bool,
        wait: bool,
        kana: bool,
        default_color: bool,
    },
    LoopTest {
        targets: Vec<VariableTarget>,
        read: Vec<(VariableId, Vec<i64>)>,
        jump: u32,
    },
    StringData {
        target: VariableTarget,
    },
    ReuseLine,
    SetFont,
    FontStyle {
        add: bool,
    },
    ForceKana,
    DataTableColumnOptions,
    Input {
        string: bool,
        one: bool,
        buttons_only: bool,
    },
    TimedInput {
        string: bool,
        one: bool,
    },
    PrimitiveInput,
    TimedWait,
    ReturnForm {
        return_depth: Option<usize>,
    },
    ClearLine,
    Redraw,
    SetColor {
        background: bool,
    },
    Tooltip {
        command: TooltipCommand,
    },
    ResetStain,
    DrawLine,
    Throw,
    Assert,
    SkipDisplay,
    MessageSkip,
    Await,
    Audio {
        command: AudioCommand,
        has_path: bool,
        has_value: bool,
    },
    BackgroundImage {
        command: BackgroundImageCommand,
    },
    Graphics {
        command: GraphicsCommand,
        matrix: Option<(VariableId, usize)>,
    },
    GraphicsStatementDone,
    SaveDataSlot {
        description: ExprCode,
    },
    SaveDataDescription {
        slot: i64,
    },
    DeleteData,
    LoadData,
    LoadChara,
    SaveCharaStage {
        expressions: Vec<ExprCode>,
        next: usize,
        values: Vec<Value>,
        character_count: Option<u32>,
        seen: std::collections::BTreeSet<u32>,
    },
    StringLength {
        unicode: bool,
    },
    EncodeUnicode,
    Randomize,
    Assign {
        variable: VariableId,
        value: Value,
        add: bool,
    },
    BeginUpdate {
        variable: VariableId,
        value: ExprCode,
        operation: BinaryOp,
    },
    UpdateTarget {
        variable: VariableId,
        indices: Vec<ExprCode>,
        operation: BinaryOp,
    },
    UpdateTargetFirst {
        variable: VariableId,
        target: Vec<ExprCode>,
        value: ExprCode,
        operation: BinaryOp,
    },
    UpdateRhsFirst {
        variable: VariableId,
        target: Vec<ExprCode>,
        operation: BinaryOp,
    },
    UpdateReadRhs {
        variable: VariableId,
        target: Vec<ExprCode>,
        current: Value,
        operation: BinaryOp,
    },
    UpdateReadWrite {
        variable: VariableId,
        target: Vec<ExprCode>,
        right: Value,
        operation: BinaryOp,
    },
    UpdateWrite {
        variable: VariableId,
        value: Value,
    },
    UpdateApply {
        variable: VariableId,
        value: Value,
        operation: BinaryOp,
    },
    Times {
        variable: VariableId,
        index_count: usize,
        denominator: i64,
    },
    TimesTarget {
        variable: VariableId,
        target: Vec<ExprCode>,
        numerator: ExprCode,
        denominator: i64,
        static_factor: Option<u64>,
    },
    TimesRead {
        variable: VariableId,
        target: Vec<ExprCode>,
        indices: Vec<i64>,
        denominator: i64,
        static_factor: Option<u64>,
    },
    TimesWrite {
        variable: VariableId,
        value: Value,
    },
    BitUpdateTarget {
        variable: VariableId,
        bits: Vec<ExprCode>,
        operation: BitOperation,
    },
    BitUpdateBit {
        variable: VariableId,
        indices: Vec<i64>,
        bits: Vec<ExprCode>,
        next: usize,
        operation: BitOperation,
    },
    BitUpdateExpression {
        variable: VariableId,
        target: Vec<ExprCode>,
        bits: Vec<ExprCode>,
        next: usize,
        operation: BitOperation,
    },
    BitUpdateRead {
        variable: VariableId,
        target: Vec<ExprCode>,
        bit: i64,
        bits: Vec<ExprCode>,
        next: usize,
        operation: BitOperation,
    },
    BitUpdateWrite {
        variable: VariableId,
        target: Vec<ExprCode>,
        value: Value,
        bits: Vec<ExprCode>,
        next: usize,
        operation: BitOperation,
    },
    SwapLeft {
        left_variable: VariableId,
        right: VariableTarget,
    },
    SwapRight {
        left_variable: VariableId,
        left_values: Vec<Value>,
        right_variable: VariableId,
    },
    Swap {
        left_variable: VariableId,
        left_index_count: usize,
        right_variable: VariableId,
    },
    ArrayCopy,
    ArrayRemove {
        variable: VariableId,
        index_count: usize,
    },
    ArraySortStart {
        variable: VariableId,
        index_count: usize,
        descending: bool,
        has_start: bool,
        count: Option<ExprCode>,
    },
    ArraySortCount {
        variable: VariableId,
        index_count: usize,
        descending: bool,
        has_start: bool,
        preceding: Vec<Value>,
    },
    ArraySort {
        variable: VariableId,
        index_count: usize,
        descending: bool,
        has_start: bool,
        has_count: bool,
    },
    ArrayShiftTarget {
        variable: VariableId,
        shift: ExprCode,
        fill: ExprCode,
        start: Option<ExprCode>,
        count: Option<ExprCode>,
    },
    ArrayShiftAmount {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        fill: ExprCode,
        start: Option<ExprCode>,
        count: Option<ExprCode>,
    },
    ArrayShiftApply {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        has_start: bool,
        has_count: bool,
    },
    ArrayShiftStart {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        fill: ExprCode,
        count: Option<ExprCode>,
    },
    ArrayShiftCount {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        fill: ExprCode,
        start: i64,
        has_count: bool,
    },
    ArrayShiftFillAfterRange {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        start: i64,
        count: Option<i64>,
    },
    ArrayShiftRange {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        fill: ExprCode,
        has_start: bool,
        has_count: bool,
    },
    ArrayShiftFill {
        variable: VariableId,
        prefix: Vec<i64>,
        length: usize,
        shift: i64,
        start: usize,
        end: usize,
    },
    AddCharacters {
        expressions: Vec<ExprCode>,
        next: usize,
        special: bool,
    },
    AddCopyCharacters {
        expressions: Vec<ExprCode>,
        next: usize,
    },
    CharacterOperation {
        operation: CharacterOperation,
    },
    PickupCharacters {
        expressions: Vec<ExprCode>,
        allow_negative: Vec<bool>,
        next: usize,
        slots: Vec<u32>,
        #[serde(default)]
        initial_count: u32,
    },
    SortCharacters {
        variable: VariableId,
        descending: bool,
    },
    ParameterUpdate,
    SetInternal {
        variable: VariableId,
    },
    SetManyTarget {
        variable: VariableId,
        expressions: Vec<ExprCode>,
    },
    SetManyValues {
        target: VariableTarget,
    },
    SetManyApply {
        variable: VariableId,
        values: Vec<Value>,
    },
    SetManyValue {
        variable: VariableId,
        indices: Vec<i64>,
        expressions: Vec<ExprCode>,
        next: usize,
    },
    DeclareDynamic {
        variable: VariableId,
    },
    InitializeLocal {
        variable: VariableId,
    },
    FrameInitializer {
        call: super::FrameInitializationCall,
        variables: Vec<VariableId>,
        variable_index: usize,
        value_index: usize,
    },
    DynamicGoto {
        optional: bool,
        missing_target: Option<u32>,
    },
    VarSetTarget {
        variable: VariableId,
        value: Option<ExprCode>,
        start: Option<ExprCode>,
        end: Option<ExprCode>,
    },
    VarSetApply {
        variable: VariableId,
        indices: Vec<i64>,
        has_value: bool,
        has_start: bool,
        has_end: bool,
    },
    CharacterVarSet {
        variable: VariableId,
        has_start: bool,
        has_end: bool,
        has_value: bool,
    },
    BindReferenceName {
        target: VariableId,
    },
    Split {
        target: VariableId,
        count: VariableId,
        count_index_count: usize,
    },
    HtmlTagSplit {
        output: VariableId,
        count: VariableId,
        count_index_count: usize,
    },
    Call {
        function: u32,
        jobs: super::ExpressionArgumentJobs,
        prepared: super::PreparedCallArguments,
        tail: bool,
    },
    CallDefault {
        entry: u32,
        jobs: Vec<super::DefaultArgumentJob>,
        next: usize,
        non_suspending: bool,
    },
    DynamicCall {
        arguments: Vec<Option<ExprCode>>,
        tail: bool,
        optional: bool,
        expression_only: bool,
        missing_target: Option<u32>,
    },
    CallTrain,
    DoTrain,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PendingExpression {
    Print {
        machine: ExpressionMachine,
        debug: bool,
        plain: bool,
        newline: bool,
        column: Option<bool>,
        kana: bool,
        default_color: bool,
        span: Span,
    },
    Set {
        machine: ExpressionMachine,
        target: VariableTarget,
        span: Span,
    },
    Add {
        machine: ExpressionMachine,
        target: VariableTarget,
        span: Span,
    },
    Update {
        machine: ExpressionMachine,
        variable: VariableId,
        indices: Vec<i64>,
        operation: BinaryOp,
        span: Span,
    },
    JumpIfFalse {
        machine: ExpressionMachine,
        target: u32,
        span: Span,
    },
    Return {
        machine: ExpressionMachine,
        expressions: std::sync::Arc<[ExprCode]>,
        next: usize,
        values: Vec<Value>,
        function_value: bool,
        return_depth: Option<usize>,
        span: Span,
    },
    Values {
        machine: ExpressionMachine,
        expressions: Vec<ExprCode>,
        next: usize,
        values: Vec<Value>,
        continuation: Box<ExpressionContinuation>,
        span: Span,
    },
}

impl PendingExpression {
    pub(super) const fn span(&self) -> Span {
        match self {
            Self::Print { span, .. }
            | Self::Set { span, .. }
            | Self::Add { span, .. }
            | Self::Update { span, .. }
            | Self::JumpIfFalse { span, .. }
            | Self::Return { span, .. }
            | Self::Values { span, .. } => *span,
        }
    }

    pub(super) const fn machine(&self) -> &ExpressionMachine {
        match self {
            Self::Print { machine, .. }
            | Self::Set { machine, .. }
            | Self::Add { machine, .. }
            | Self::Update { machine, .. }
            | Self::JumpIfFalse { machine, .. }
            | Self::Return { machine, .. }
            | Self::Values { machine, .. } => machine,
        }
    }

    pub(super) const fn machine_mut(&mut self) -> &mut ExpressionMachine {
        match self {
            Self::Print { machine, .. }
            | Self::Set { machine, .. }
            | Self::Add { machine, .. }
            | Self::Update { machine, .. }
            | Self::JumpIfFalse { machine, .. }
            | Self::Return { machine, .. }
            | Self::Values { machine, .. } => machine,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpressionMachine {
    pub(super) frames: Vec<ExpressionFrame>,
    pub(super) call: Option<ExpressionCall>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_and_spilled_stacks_preserve_snapshot_encoding() {
        let mut machine = ExpressionMachine::new(smallvec::smallvec![super::super::ExprOp::Int(0)]);
        for value in [Value::Int(1), Value::Int(2), Value::Int(3)] {
            let stack = &mut machine.frames[0].stack;
            stack.push(value);
            let encoded = rmp_serde::to_vec_named(stack).unwrap();
            assert_eq!(encoded, rmp_serde::to_vec_named(&stack.to_vec()).unwrap());
            let restored: Vec<Value> = rmp_serde::from_slice(&encoded).unwrap();
            assert_eq!(restored, stack.as_slice());
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExpressionTranslation {
    pub(super) table: brera_core::TranslationTable,
    pub(super) try_translate: bool,
    pub(super) suppress_all_fallback: bool,
    #[serde(default)]
    pub(super) all_reads: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExpressionCall {
    pub(super) return_depth: usize,
    pub(super) return_type: ValueType,
    pub(super) span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExpressionFrame {
    pub(super) code: ExprCode,
    pub(super) pc: usize,
    pub(super) stack: SmallVec<[Value; 2]>,
    pub(super) sink: ExpressionSink,
    #[serde(default)]
    pub(super) translation: ExpressionTranslation,
    #[serde(skip)]
    xml_retained_bytes: CachedXmlBytes,
}

#[derive(Clone, Debug, Default)]
struct CachedXmlBytes(Option<usize>);

impl PartialEq for CachedXmlBytes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for CachedXmlBytes {}

pub(super) enum ExpressionProgress {
    Complete(Value),
    Suspended(VmEvent),
    Call {
        function: u32,
        values: super::PreparedCallArguments,
    },
}

impl ExpressionMachine {
    pub(super) fn new(code: ExprCode) -> Self {
        Self::new_with_translation(code, ExpressionTranslation::default())
    }

    pub(super) fn new_with_translation(code: ExprCode, translation: ExpressionTranslation) -> Self {
        Self::new_with_frames(code, translation, Vec::new())
    }

    pub(super) fn new_with_frames(
        code: ExprCode,
        translation: ExpressionTranslation,
        mut frames: Vec<ExpressionFrame>,
    ) -> Self {
        debug_assert!(frames.is_empty());
        if frames.capacity() == 0 {
            frames.reserve_exact(1);
        }
        frames.push(ExpressionFrame {
            code,
            pc: 0,
            stack: SmallVec::new(),
            sink: ExpressionSink::Root,
            translation,
            xml_retained_bytes: CachedXmlBytes(Some(0)),
        });
        Self { frames, call: None }
    }

    pub(super) fn push(&mut self, code: ExprCode, sink: ExpressionSink) {
        let translation = self
            .frames
            .last()
            .map_or_else(ExpressionTranslation::default, |frame| frame.translation);
        self.push_with_translation(code, sink, translation);
    }

    pub(super) fn push_with_translation(
        &mut self,
        code: ExprCode,
        sink: ExpressionSink,
        translation: ExpressionTranslation,
    ) {
        let xml_retained_bytes = CachedXmlBytes(Some(
            super::persistence::xml_sink_retained_bytes(&sink, false).unwrap_or(usize::MAX),
        ));
        self.frames.push(ExpressionFrame {
            code,
            pc: 0,
            stack: SmallVec::new(),
            sink,
            translation,
            xml_retained_bytes,
        });
    }

    pub(super) fn refresh_xml_retained_bytes(&mut self) {
        for frame in &mut self.frames {
            if frame.xml_retained_bytes.0.is_none() {
                frame.xml_retained_bytes.0 = Some(
                    super::persistence::xml_sink_retained_bytes(&frame.sink, false)
                        .unwrap_or(usize::MAX),
                );
            }
        }
    }

    pub(super) fn xml_retained_bytes(&self) -> Option<usize> {
        self.frames.iter().try_fold(0_usize, |total, frame| {
            total.checked_add(frame.xml_retained_bytes.0?)
        })
    }

    pub(super) fn active_translation(&self) -> ExpressionTranslation {
        self.frames
            .last()
            .map_or_else(ExpressionTranslation::default, |frame| frame.translation)
    }

    pub(super) fn push_value(&mut self, value: Value) -> Result<(), &'static str> {
        let Some(frame) = self.frames.last_mut() else {
            return Err("expression continuation has no parent frame");
        };
        frame.stack.push(value);
        Ok(())
    }
}
