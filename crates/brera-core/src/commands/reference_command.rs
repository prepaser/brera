#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ReferenceCommand {
    Direct,
    ByName,
}

pub(crate) fn parse(command: &str) -> Option<ReferenceCommand> {
    match command {
        "REF" => Some(ReferenceCommand::Direct),
        "REFBYNAME" => Some(ReferenceCommand::ByName),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::ReferenceCommand;

    #[test]
    fn classifies_reference_binding_modes() {
        assert_eq!(super::parse("REF"), Some(ReferenceCommand::Direct));
        assert_eq!(super::parse("REFBYNAME"), Some(ReferenceCommand::ByName));
    }
}
