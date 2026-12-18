use super::*;

pub(super) fn finish_background_image(
    vm: &mut Vm,
    values: Vec<Value>,
    command: BackgroundImageCommand,
    span: Span,
) -> Option<VmEvent> {
    let request = match command {
        BackgroundImageCommand::Set => {
            let Some(name) = values.first() else {
                return Some(vm.fault(
                    "E_EXPR_STATE",
                    "SETBGIMAGE continuation requires a name",
                    span,
                ));
            };
            let depth = match values.get(1) {
                Some(value) => match value.as_string().trim().parse::<i64>() {
                    Ok(value) => value,
                    Err(_) => {
                        return Some(vm.fault(
                            "E_BACKGROUND_DEPTH",
                            "SETBGIMAGE depth must be a signed 64-bit integer",
                            span,
                        ));
                    }
                },
                None => 0,
            };
            let opacity = match values.get(2) {
                Some(value) => match value.as_string().trim().parse::<i64>() {
                    Ok(value) => value,
                    Err(_) => {
                        return Some(vm.fault(
                            "E_BACKGROUND_OPACITY",
                            "SETBGIMAGE opacity must be a signed 64-bit integer",
                            span,
                        ));
                    }
                },
                None => 255,
            };
            HostRequest::SetBackgroundImage {
                name: name.as_string(),
                depth,
                opacity,
            }
        }
        BackgroundImageCommand::Remove => {
            let Some(name) = values.first() else {
                return Some(vm.fault(
                    "E_EXPR_STATE",
                    "REMOVEBGIMAGE continuation requires a name",
                    span,
                ));
            };
            HostRequest::RemoveBackgroundImage {
                name: name.as_string(),
            }
        }
        BackgroundImageCommand::Clear => HostRequest::ClearBackgroundImage,
    };
    match vm.suspend_host_with(request, HostContinuation::BackgroundImage, span) {
        Ok(event) => Some(event),
        Err(fault) => Some(VmEvent::Fault { fault }),
    }
}
