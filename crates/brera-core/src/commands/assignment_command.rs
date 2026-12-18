#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AssignmentCommand {
    Set,
    Add,
    Power,
}

pub(crate) fn parse(command: &str) -> Option<AssignmentCommand> {
    match command {
        "SET" => Some(AssignmentCommand::Set),
        "ADD" => Some(AssignmentCommand::Add),
        "POWER" => Some(AssignmentCommand::Power),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::AssignmentCommand;

    #[test]
    fn classifies_assignment_helpers() {
        assert_eq!(super::parse("SET"), Some(AssignmentCommand::Set));
        assert_eq!(super::parse("ADD"), Some(AssignmentCommand::Add));
        assert_eq!(super::parse("POWER"), Some(AssignmentCommand::Power));
    }
}
