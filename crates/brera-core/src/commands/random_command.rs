#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RandomCommand {
    Seed,
    Dump,
    Init,
}

pub(crate) fn parse(command: &str) -> Option<RandomCommand> {
    match command {
        "RANDOMIZE" => Some(RandomCommand::Seed),
        "DUMPRAND" => Some(RandomCommand::Dump),
        "INITRAND" => Some(RandomCommand::Init),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::RandomCommand;

    #[test]
    fn classifies_rng_state_commands() {
        assert_eq!(super::parse("RANDOMIZE"), Some(RandomCommand::Seed));
        assert_eq!(super::parse("DUMPRAND"), Some(RandomCommand::Dump));
        assert_eq!(super::parse("INITRAND"), Some(RandomCommand::Init));
    }
}
