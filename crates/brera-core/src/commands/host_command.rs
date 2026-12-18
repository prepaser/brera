#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HostCommand {
    AsyncStart,
    ClearTextBox,
    SetTextBox,
    GetTime,
}

pub(crate) fn parse(command: &str) -> Option<HostCommand> {
    Some(match command {
        "ASYNCSTART" => HostCommand::AsyncStart,
        "CLEARTEXTBOX" => HostCommand::ClearTextBox,
        "SETTEXTBOX" => HostCommand::SetTextBox,
        "GETTIME" => HostCommand::GetTime,
        _ => return None,
    })
}
