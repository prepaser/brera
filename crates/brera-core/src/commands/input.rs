#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InputSpec {
    Input {
        string: bool,
        one: bool,
        buttons_only: bool,
    },
    InputAny,
    Primitive,
    TimedInput {
        string: bool,
        one: bool,
    },
    TimedWait,
    Wait {
        any_key: bool,
        force: bool,
    },
}

impl InputSpec {
    pub(crate) const fn ignores_arguments(self) -> bool {
        matches!(self, Self::Wait { .. })
    }
}

pub(crate) fn parse(command: &str) -> Option<InputSpec> {
    Some(match command {
        "INPUT" => InputSpec::Input {
            string: false,
            one: false,
            buttons_only: false,
        },
        "ONEINPUT" => InputSpec::Input {
            string: false,
            one: true,
            buttons_only: false,
        },
        "INPUTS" => InputSpec::Input {
            string: true,
            one: false,
            buttons_only: false,
        },
        "ONEINPUTS" => InputSpec::Input {
            string: true,
            one: true,
            buttons_only: false,
        },
        "BINPUT" => InputSpec::Input {
            string: false,
            one: false,
            buttons_only: true,
        },
        "BINPUTS" => InputSpec::Input {
            string: true,
            one: false,
            buttons_only: true,
        },
        "ONEBINPUT" => InputSpec::Input {
            string: false,
            one: true,
            buttons_only: true,
        },
        "ONEBINPUTS" => InputSpec::Input {
            string: true,
            one: true,
            buttons_only: true,
        },
        "INPUTANY" => InputSpec::InputAny,
        "TINPUT" => InputSpec::TimedInput {
            string: false,
            one: false,
        },
        "TINPUTS" => InputSpec::TimedInput {
            string: true,
            one: false,
        },
        "TONEINPUT" => InputSpec::TimedInput {
            string: false,
            one: true,
        },
        "TONEINPUTS" => InputSpec::TimedInput {
            string: true,
            one: true,
        },
        "INPUTMOUSEKEY" => InputSpec::Primitive,
        "WAIT" => InputSpec::Wait {
            any_key: false,
            force: false,
        },
        "WAITANYKEY" => InputSpec::Wait {
            any_key: true,
            force: false,
        },
        "FORCEWAIT" => InputSpec::Wait {
            any_key: false,
            force: true,
        },
        "TWAIT" => InputSpec::TimedWait,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::InputSpec;

    #[test]
    fn classifies_input_semantics() {
        assert_eq!(
            super::parse("ONEBINPUTS"),
            Some(InputSpec::Input {
                string: true,
                one: true,
                buttons_only: true,
            })
        );
        assert_eq!(
            super::parse("TONEINPUT"),
            Some(InputSpec::TimedInput {
                string: false,
                one: true,
            })
        );
        assert_eq!(
            super::parse("WAITANYKEY"),
            Some(InputSpec::Wait {
                any_key: true,
                force: false,
            })
        );
        assert!(super::parse("INPUT_UNKNOWN").is_none());
    }
}
