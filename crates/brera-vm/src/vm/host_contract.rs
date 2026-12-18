use super::super::*;

pub(in crate::vm) fn is_valid(request: &HostRequest, continuation: &HostContinuation) -> bool {
    use HostContinuation as C;
    use HostRequest as R;

    matches!(
        (continuation, request),
        (C::Result, R::Timer { .. } | R::Graphics { .. })
            | (C::SaveData, R::WriteSaveData { .. })
            | (C::DeleteData, R::DeleteFile { .. })
            | (C::LoadData { .. }, R::ReadSaveData { .. })
            | (C::LoadGlobal, R::ReadGlobalData { .. })
            | (C::SaveGlobal, R::WriteDataFile { file_type: 1, .. })
            | (
                C::GetTime | C::SaveGameClock | C::ShopAutoSaveClock,
                R::Clock
            )
            | (C::LoadChara, R::ReadDataFile { file_type: 3, .. })
            | (C::SaveChara, R::WriteDataFile { file_type: 3, .. })
            | (C::ExpressionLoadText, R::ReadFile { .. })
            | (C::ExpressionSaveText, R::WriteFile { .. })
            | (C::ExpressionOutputLog, R::OutputLog { .. })
            | (
                C::ExpressionGetTime
                    | C::ExpressionGetTimes
                    | C::ExpressionGetSecond
                    | C::ExpressionGetMillisecond,
                R::Clock
            )
            | (C::ExpressionGetDisplayLine, R::DisplayLine { .. })
            | (
                C::ExpressionHtmlString,
                R::HtmlDisplayLine { .. } | R::HtmlPopPrinting
            )
            | (
                C::ExpressionHtmlLayoutInteger | C::ExpressionHtmlSubstring,
                R::HtmlLayout { .. }
            )
            | (C::ExpressionLineString, R::LineString { .. })
            | (C::ExpressionClientSize, R::ClientSize { .. })
            | (C::ExpressionActiveState, R::ActiveState)
            | (C::ExpressionKeyState, R::KeyState { .. })
            | (C::ExpressionMousePosition, R::MousePosition { .. })
            | (C::ExpressionHoveredButton, R::HoveredButton)
            | (C::ExpressionTextBox { .. } | C::TextBox, R::TextBox { .. })
            | (C::ExpressionTextBoxPosition, R::TextBoxPosition { .. })
            | (C::ExpressionFontAvailable, R::FontAvailable { .. })
            | (
                C::ExpressionDataTableRowId | C::ExpressionDataTableRowAdd { .. },
                R::TimePoint
            )
            | (
                C::ExpressionSpriteCreated | C::ExpressionSpriteCreatedCapture,
                R::SpriteCreated { .. }
            )
            | (C::ExpressionSpriteState, R::SpriteState { .. })
            | (
                C::ExpressionGraphics | C::ExpressionStatementGraphics,
                R::Graphics { .. }
            )
            | (C::ExpressionMemoryUsage, R::MemoryUsage)
            | (C::Audio, R::Audio { .. })
            | (C::UpdateCheck, R::UpdateCheck { .. })
            | (
                C::SaveGameRead { .. },
                R::ReadSaveData { .. } | R::ReadSaveHeader { .. }
            )
            | (
                C::SaveGameWrite | C::ShopAutoSaveWrite,
                R::WriteSaveData { .. }
            )
            | (
                C::BackgroundImage,
                R::SetBackgroundImage { .. }
                    | R::RemoveBackgroundImage { .. }
                    | R::ClearBackgroundImage
            )
            | (C::ExpressionFileExists, R::FileExists { .. })
            | (C::ExpressionEnumFilesExists, R::DirectoryExists { .. })
            | (
                C::ExpressionFindCharaData { .. }
                    | C::ExpressionFindVarData { .. }
                    | C::ExpressionEnumFiles { .. },
                R::ListFiles { .. }
            )
            | (
                C::ExpressionCheckData,
                R::ReadSaveHeader { .. }
                    | R::ReadSaveData { .. }
                    | R::ReadGlobalData { .. }
                    | R::ReadDataFile { .. }
            )
            | (
                C::ExpressionAsyncInteger { ready: true },
                R::AsyncStatus { .. }
            )
            | (
                C::ExpressionAsyncInteger { ready: false },
                R::AsyncStart { .. }
                    | R::AsyncStatus { .. }
                    | R::AsyncCancel { .. }
                    | R::AsyncRelease { .. }
            )
            | (C::ExpressionAsyncString, R::AsyncError { .. })
            | (C::ExpressionAsyncWait { .. }, R::AsyncWait { .. })
            | (
                C::ExpressionSharedMemory,
                R::SharedMemoryAvailable
                    | R::SharedMemoryAllocate { .. }
                    | R::SharedMemorySize { .. }
                    | R::SharedMemoryFree { .. }
                    | R::SharedMemoryRead { .. }
                    | R::SharedMemoryWrite { .. }
                    | R::SharedMemoryAdd { .. }
                    | R::SharedMemoryCompareExchange { .. }
            )
    )
}

pub(in crate::vm) fn is_restore_safe(request: &HostRequest) -> bool {
    matches!(
        request,
        HostRequest::ReadFile { .. }
            | HostRequest::ListFiles { .. }
            | HostRequest::DirectoryExists { .. }
            | HostRequest::FileExists { .. }
            | HostRequest::ReadSaveHeader { .. }
            | HostRequest::ReadSaveData { .. }
            | HostRequest::ReadGlobalData { .. }
            | HostRequest::ReadDataFile { .. }
            | HostRequest::Clock
            | HostRequest::TimePoint
            | HostRequest::DisplayLine { .. }
            | HostRequest::HtmlDisplayLine { .. }
            | HostRequest::HtmlLayout { .. }
            | HostRequest::LineString { .. }
            | HostRequest::ClientSize { .. }
            | HostRequest::ActiveState
            | HostRequest::KeyState { .. }
            | HostRequest::MousePosition { .. }
            | HostRequest::HoveredButton
            | HostRequest::FontAvailable { .. }
            | HostRequest::SpriteCreated { .. }
            | HostRequest::SpriteState { .. }
            | HostRequest::Timer { .. }
            | HostRequest::AsyncStart { .. }
            | HostRequest::AsyncStatus { .. }
            | HostRequest::AsyncError { .. }
            | HostRequest::SharedMemoryAvailable
            | HostRequest::SharedMemorySize { .. }
            | HostRequest::SharedMemoryRead { .. }
    )
}
