use super::*;
use brera_core::EraString;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HostContinuation {
    #[default]
    Result,
    SaveData,
    DeleteData,
    LoadData {
        slot: i64,
    },
    LoadGlobal,
    SaveGlobal,
    GetTime,
    LoadChara,
    SaveChara,
    ExpressionLoadText,
    ExpressionSaveText,
    ExpressionOutputLog,
    ExpressionGetTime,
    ExpressionGetTimes,
    ExpressionGetSecond,
    ExpressionGetMillisecond,
    ExpressionMemoryUsage,
    ExpressionGetDisplayLine,
    ExpressionHtmlString,
    ExpressionHtmlLayoutInteger,
    ExpressionHtmlSubstring,
    ExpressionLineString,
    ExpressionClientSize,
    ExpressionActiveState,
    ExpressionKeyState,
    ExpressionMousePosition,
    ExpressionHoveredButton,
    ExpressionTextBox {
        string: bool,
    },
    ExpressionTextBoxPosition,
    ExpressionFontAvailable,
    ExpressionDataTableRowId,
    ExpressionDataTableRowAdd {
        table: EraString,
        values: Vec<(EraString, Option<DataValue>)>,
        #[serde(default)]
        generation: Option<u64>,
    },
    ExpressionSpriteCreated,
    ExpressionSpriteCreatedCapture,
    ExpressionSpriteState,
    ExpressionGraphics,
    ExpressionStatementGraphics,
    Audio,
    UpdateCheck,
    SaveGameRead {
        slot: u32,
    },
    SaveGameClock,
    SaveGameWrite,
    ShopAutoSaveClock,
    ShopAutoSaveWrite,
    BackgroundImage,
    TextBox,
    ExpressionFileExists,
    ExpressionFindCharaData {
        pattern: String,
    },
    ExpressionFindVarData {
        pattern: String,
    },
    ExpressionEnumFilesExists,
    ExpressionEnumFiles {
        pattern: String,
        output: Option<VariableId>,
    },
    ExpressionCheckData,
    ExpressionAsyncInteger {
        ready: bool,
    },
    ExpressionAsyncString,
    ExpressionAsyncWait {
        string: bool,
    },
    ExpressionSharedMemory,
}

impl HostContinuation {
    pub(super) fn is_expression(&self) -> bool {
        matches!(
            self,
            Self::ExpressionLoadText
                | Self::ExpressionSaveText
                | Self::ExpressionOutputLog
                | Self::ExpressionGetTime
                | Self::ExpressionGetTimes
                | Self::ExpressionGetSecond
                | Self::ExpressionGetMillisecond
                | Self::ExpressionGetDisplayLine
                | Self::ExpressionHtmlString
                | Self::ExpressionHtmlLayoutInteger
                | Self::ExpressionHtmlSubstring
                | Self::ExpressionLineString
                | Self::ExpressionClientSize
                | Self::ExpressionActiveState
                | Self::ExpressionKeyState
                | Self::ExpressionMousePosition
                | Self::ExpressionHoveredButton
                | Self::ExpressionTextBox { .. }
                | Self::ExpressionTextBoxPosition
                | Self::ExpressionFontAvailable
                | Self::ExpressionDataTableRowId
                | Self::ExpressionDataTableRowAdd { .. }
                | Self::ExpressionSpriteCreated
                | Self::ExpressionSpriteCreatedCapture
                | Self::ExpressionSpriteState
                | Self::ExpressionGraphics
                | Self::ExpressionStatementGraphics
                | Self::ExpressionMemoryUsage
                | Self::ExpressionFileExists
                | Self::ExpressionFindCharaData { .. }
                | Self::ExpressionFindVarData { .. }
                | Self::ExpressionEnumFilesExists
                | Self::ExpressionEnumFiles { .. }
                | Self::ExpressionCheckData
                | Self::ExpressionAsyncInteger { .. }
                | Self::ExpressionAsyncString
                | Self::ExpressionAsyncWait { .. }
                | Self::ExpressionSharedMemory
        )
    }
}
