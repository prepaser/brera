use crate::BitOperation;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArrayCommand {
    Split,
    Swap,
    Copy,
    Remove,
    Sort,
    Shift,
    Bit(BitOperation),
}

impl ArrayCommand {
    pub(crate) fn accepts(self, count: usize) -> bool {
        match self {
            Self::Split => (3..=4).contains(&count),
            Self::Swap | Self::Copy => count == 2,
            Self::Remove => count == 3,
            Self::Sort => (1..=4).contains(&count),
            Self::Shift => (3..=5).contains(&count),
            Self::Bit(_) => count >= 2,
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<ArrayCommand> {
    Some(match command {
        "SPLIT" => ArrayCommand::Split,
        "SWAP" => ArrayCommand::Swap,
        "ARRAYCOPY" => ArrayCommand::Copy,
        "ARRAYREMOVE" => ArrayCommand::Remove,
        "ARRAYSORT" => ArrayCommand::Sort,
        "ARRAYSHIFT" => ArrayCommand::Shift,
        "SETBIT" => ArrayCommand::Bit(BitOperation::Set),
        "CLEARBIT" => ArrayCommand::Bit(BitOperation::Clear),
        "INVERTBIT" => ArrayCommand::Bit(BitOperation::Invert),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::BitOperation;

    use super::ArrayCommand;

    #[test]
    fn classifies_array_commands_and_arities() {
        let split = super::parse("SPLIT").expect("SPLIT");
        assert_eq!(split, ArrayCommand::Split);
        assert!(split.accepts(3));
        assert!(split.accepts(4));
        assert!(!split.accepts(2));

        let bit = super::parse("INVERTBIT").expect("INVERTBIT");
        assert_eq!(bit, ArrayCommand::Bit(BitOperation::Invert));
        assert!(bit.accepts(2));
        assert!(bit.accepts(8));
    }
}
