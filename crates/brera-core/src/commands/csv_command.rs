#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CsvCommand {
    Status { string_result: bool },
    Name,
}

impl CsvCommand {
    pub(crate) const fn arity(self) -> (usize, usize) {
        match self {
            Self::Status { .. } => (2, 3),
            Self::Name => (1, 2),
        }
    }

    pub(crate) const fn result_variable(self) -> &'static str {
        match self {
            Self::Status {
                string_result: false,
            } => "RESULT",
            Self::Status {
                string_result: true,
            }
            | Self::Name => "RESULTS",
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<CsvCommand> {
    match command {
        "CSVBASE" | "CSVABL" | "CSVTALENT" | "CSVMARK" | "CSVEXP" | "CSVRELATION" | "CSVJUEL"
        | "CSVEQUIP" | "CSVCFLAG" => Some(CsvCommand::Status {
            string_result: false,
        }),
        "CSVCSTR" => Some(CsvCommand::Status {
            string_result: true,
        }),
        "CSVNAME" | "CSVCALLNAME" | "CSVNICKNAME" | "CSVMASTERNAME" => Some(CsvCommand::Name),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::CsvCommand;

    #[test]
    fn classifies_csv_result_domains() {
        assert_eq!(
            super::parse("CSVBASE"),
            Some(CsvCommand::Status {
                string_result: false,
            })
        );
        assert_eq!(
            super::parse("CSVCSTR"),
            Some(CsvCommand::Status {
                string_result: true,
            })
        );
        assert_eq!(super::parse("CSVNAME"), Some(CsvCommand::Name));
    }

    #[test]
    fn command_arities_match_builtin_registry() {
        for name in ["CSVBASE", "CSVCSTR", "CSVNAME", "CSVCALLNAME"] {
            let spec = super::parse(name).expect("CSV command");
            let (minimum, maximum) = spec.arity();
            let form = crate::builtin(name)
                .expect("builtin registry entry")
                .forms
                .iter()
                .find(|form| matches!(form.kind, crate::BuiltinKind::Command))
                .expect("command form");
            assert_eq!(minimum, usize::from(form.min_arity), "{name}");
            assert_eq!(
                maximum,
                form.max_arity.map(usize::from).unwrap_or(usize::MAX),
                "{name}"
            );
        }
    }
}
