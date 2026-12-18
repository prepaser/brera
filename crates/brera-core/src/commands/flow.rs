#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FlowCommand {
    Begin(Option<BeginSpec>),
    Call(CallSpec),
    CallEvent,
    Catch,
    EndCatch,
    Goto(GotoSpec),
    Return(ReturnKind),
    TryList(TryListKind),
    TryListEnd,
    TryListItem,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct BeginSpec {
    pub function: &'static str,
    pub phase: crate::SystemPhase,
    pub force: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CallSpec {
    pub dynamic: bool,
    pub expression_only: bool,
    pub optional: bool,
    pub tail: bool,
    pub catches_missing: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GotoSpec {
    pub dynamic: bool,
    pub missing: MissingTarget,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MissingTarget {
    Catch,
    Error,
    Fallthrough,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReturnKind {
    Form,
    Function,
    Procedure,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TryListKind {
    Call,
    Goto,
    Jump,
}

pub(crate) fn parse(command: &str, argument: &str) -> Option<FlowCommand> {
    let flow = match command {
        "BEGIN" | "FORCE_BEGIN" => FlowCommand::Begin(begin(argument)),
        "GOTO" => FlowCommand::Goto(GotoSpec {
            dynamic: false,
            missing: MissingTarget::Error,
        }),
        "TRYGOTO" => FlowCommand::Goto(GotoSpec {
            dynamic: false,
            missing: MissingTarget::Fallthrough,
        }),
        "TRYCGOTO" => FlowCommand::Goto(GotoSpec {
            dynamic: false,
            missing: MissingTarget::Catch,
        }),
        "GOTOFORM" => FlowCommand::Goto(GotoSpec {
            dynamic: true,
            missing: MissingTarget::Error,
        }),
        "TRYGOTOFORM" => FlowCommand::Goto(GotoSpec {
            dynamic: true,
            missing: MissingTarget::Fallthrough,
        }),
        "TRYCGOTOFORM" => FlowCommand::Goto(GotoSpec {
            dynamic: true,
            missing: MissingTarget::Catch,
        }),
        "CALL" | "CALLF" | "JUMP" | "TRYCALL" | "TRYCALLF" | "TRYJUMP" | "TRYCCALL"
        | "TRYCJUMP" => FlowCommand::Call(call_spec(command, false)),
        "CALLFORM" | "CALLFORMF" | "TRYCALLFORM" | "TRYCALLFORMF" | "TRYCCALLFORM" | "JUMPFORM"
        | "TRYJUMPFORM" | "TRYCJUMPFORM" => FlowCommand::Call(call_spec(command, true)),
        "CALLEVENT" => FlowCommand::CallEvent,
        "CATCH" => FlowCommand::Catch,
        "ENDCATCH" => FlowCommand::EndCatch,
        "RETURN" => FlowCommand::Return(ReturnKind::Procedure),
        "RETURNF" => FlowCommand::Return(ReturnKind::Function),
        "RETURNFORM" => FlowCommand::Return(ReturnKind::Form),
        "TRYCALLLIST" => FlowCommand::TryList(TryListKind::Call),
        "TRYGOTOLIST" => FlowCommand::TryList(TryListKind::Goto),
        "TRYJUMPLIST" => FlowCommand::TryList(TryListKind::Jump),
        "FUNC" => FlowCommand::TryListItem,
        "ENDFUNC" => FlowCommand::TryListEnd,
        _ => return None,
    };
    Some(flow)
}

fn begin(argument: &str) -> Option<BeginSpec> {
    let (function, phase) = match argument.trim().to_ascii_uppercase().as_str() {
        "TITLE" => ("SYSTEM_TITLE", crate::SystemPhase::Title),
        "FIRST" => ("EVENTFIRST", crate::SystemPhase::First),
        "SHOP" => ("SHOW_SHOP", crate::SystemPhase::Shop),
        "TRAIN" => ("SHOW_STATUS", crate::SystemPhase::Train),
        "AFTERTRAIN" => ("EVENTEND", crate::SystemPhase::AfterTrain),
        "TURNEND" => ("EVENTTURNEND", crate::SystemPhase::TurnEnd),
        "ABLUP" => ("SHOW_JUEL", crate::SystemPhase::Ablup),
        _ => return None,
    };
    Some(BeginSpec {
        function,
        phase,
        force: false,
    })
}

fn call_spec(command: &str, dynamic: bool) -> CallSpec {
    CallSpec {
        dynamic,
        expression_only: matches!(command, "CALLF" | "TRYCALLF" | "CALLFORMF" | "TRYCALLFORMF"),
        optional: command.starts_with("TRY"),
        tail: matches!(
            command,
            "JUMP" | "TRYJUMP" | "TRYCJUMP" | "JUMPFORM" | "TRYJUMPFORM" | "TRYCJUMPFORM"
        ),
        catches_missing: matches!(
            command,
            "TRYCCALL" | "TRYCJUMP" | "TRYCCALLFORM" | "TRYCJUMPFORM"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{CallSpec, FlowCommand, GotoSpec, MissingTarget, ReturnKind};

    #[test]
    fn classifies_call_semantics() {
        assert_eq!(
            super::parse("TRYCJUMPFORM", ""),
            Some(FlowCommand::Call(CallSpec {
                dynamic: true,
                expression_only: false,
                optional: true,
                tail: true,
                catches_missing: true,
            }))
        );
        assert_eq!(
            super::parse("CALLF", ""),
            Some(FlowCommand::Call(CallSpec {
                dynamic: false,
                expression_only: true,
                optional: false,
                tail: false,
                catches_missing: false,
            }))
        );
    }

    #[test]
    fn classifies_goto_and_return_semantics() {
        assert_eq!(
            super::parse("TRYCGOTOFORM", ""),
            Some(FlowCommand::Goto(GotoSpec {
                dynamic: true,
                missing: MissingTarget::Catch,
            }))
        );
        assert_eq!(
            super::parse("RETURNF", ""),
            Some(FlowCommand::Return(ReturnKind::Function))
        );
        assert_eq!(
            super::parse("TRYCALLLIST", ""),
            Some(FlowCommand::TryList(super::TryListKind::Call))
        );
    }

    #[test]
    fn resolves_begin_phases() {
        assert_eq!(
            super::parse("BEGIN", "aftertrain"),
            Some(FlowCommand::Begin(Some(super::BeginSpec {
                function: "EVENTEND",
                phase: crate::SystemPhase::AfterTrain,
                force: false,
            })))
        );
        assert_eq!(
            super::parse("FORCE_BEGIN", "unknown"),
            Some(FlowCommand::Begin(None))
        );
    }
}
