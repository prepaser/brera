#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrainingCommand {
    ParameterUpdate { character: bool },
    Call,
    Stop,
    Execute,
}

impl TrainingCommand {
    pub(crate) fn arity(self) -> usize {
        match self {
            Self::ParameterUpdate { character: false } | Self::Stop => 0,
            Self::ParameterUpdate { character: true } | Self::Call | Self::Execute => 1,
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<TrainingCommand> {
    Some(match command {
        "UPCHECK" => TrainingCommand::ParameterUpdate { character: false },
        "CUPCHECK" => TrainingCommand::ParameterUpdate { character: true },
        "CALLTRAIN" => TrainingCommand::Call,
        "STOPCALLTRAIN" => TrainingCommand::Stop,
        "DOTRAIN" => TrainingCommand::Execute,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::TrainingCommand;

    #[test]
    fn classifies_training_commands_and_arities() {
        assert_eq!(
            super::parse("CUPCHECK"),
            Some(TrainingCommand::ParameterUpdate { character: true })
        );
        assert_eq!(super::parse("STOPCALLTRAIN"), Some(TrainingCommand::Stop));
        assert_eq!(TrainingCommand::Execute.arity(), 1);
        assert_eq!(TrainingCommand::Stop.arity(), 0);
    }
}
