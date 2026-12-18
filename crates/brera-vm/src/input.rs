use serde::{Deserialize, Serialize};

use crate::{InputKind, Value, VmEvent};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrimitiveInput {
    pub event_type: i32,
    pub value: i32,
    pub x: i32,
    pub y: i32,
    pub map_color: i32,
    pub button_value: i64,
    pub button_text: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputWait {
    pub kind: InputKind,
    pub one: bool,
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_site: Option<String>,
    pub timeout_ms: Option<u32>,
    pub default_value: Option<Value>,
    pub display_time_remain: bool,
    pub timeout_message: Option<String>,
    pub animation_interval_ms: Option<u32>,
    pub can_click: bool,
    pub accept_buttons: bool,
    pub accept_input: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_message_skip: bool,
    pub allowed_values: Option<Vec<Value>>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl InputWait {
    pub(crate) fn plain(kind: InputKind, one: bool) -> Self {
        Self {
            kind,
            one,
            generation: 0,
            input_site: None,
            timeout_ms: None,
            default_value: None,
            display_time_remain: false,
            timeout_message: None,
            animation_interval_ms: None,
            can_click: true,
            accept_buttons: false,
            accept_input: true,
            stop_message_skip: false,
            allowed_values: None,
        }
    }

    pub(crate) fn event(&self) -> VmEvent {
        VmEvent::NeedInput {
            kind: self.kind,
            one: self.one,
            generation: self.generation,
            input_site: self.input_site.clone(),
            timeout_ms: self.timeout_ms,
            display_time_remain: self.display_time_remain,
            timeout_message: self.timeout_message.clone(),
            animation_interval_ms: self.animation_interval_ms,
            can_click: self.can_click,
            accept_buttons: self.accept_buttons,
            accept_input: self.accept_input,
            stop_messkip: self.stop_message_skip.then_some(true),
        }
    }

    pub(crate) fn validate(&self) -> Result<(), InputError> {
        let valid_default = match self.kind {
            InputKind::Integer => self
                .default_value
                .as_ref()
                .is_none_or(|value| matches!(value, Value::Int(_))),
            InputKind::String => self
                .default_value
                .as_ref()
                .is_none_or(|value| matches!(value, Value::Text(_))),
            InputKind::AnyValue => self
                .default_value
                .as_ref()
                .is_none_or(|value| !matches!(value, Value::Empty)),
            InputKind::EnterKey | InputKind::AnyKey | InputKind::PrimitiveMouseKey => {
                self.default_value.is_none()
            }
        };
        if !valid_default {
            return Err(InputError {
                code: "E_INPUT_DEFAULT",
                message: "input wait default value does not match its input kind",
            });
        }
        let valid_allowed = match self.kind {
            InputKind::Integer => self
                .allowed_values
                .as_ref()
                .is_none_or(|values| values.iter().all(|value| matches!(value, Value::Int(_)))),
            InputKind::String => self
                .allowed_values
                .as_ref()
                .is_none_or(|values| values.iter().all(|value| matches!(value, Value::Text(_)))),
            InputKind::AnyValue => self.allowed_values.is_none(),
            InputKind::EnterKey | InputKind::AnyKey | InputKind::PrimitiveMouseKey => {
                self.allowed_values.is_none()
            }
        };
        if !valid_allowed {
            return Err(InputError {
                code: "E_INPUT_ALLOWED",
                message: "input wait allowed values do not match its input kind",
            });
        }
        if self.kind == InputKind::PrimitiveMouseKey && self.accept_input {
            return Err(InputError {
                code: "E_INPUT_MODE",
                message: "primitive mouse/key input cannot accept text input",
            });
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct InputState {
    waiting: Option<InputWait>,
    generation: u64,
}

#[derive(Debug)]
pub(crate) struct InputError {
    pub code: &'static str,
    pub message: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MouseInput {
    pub button: i32,
    pub modifiers: i64,
    pub map_color: i64,
    pub selected_text: Option<String>,
}

#[derive(Debug)]
pub(crate) struct TimeoutResolution {
    pub kind: InputKind,
    pub default_value: Option<Value>,
    pub message: Option<String>,
}

impl InputState {
    pub(crate) fn restore(waiting: Option<InputWait>, generation: u64) -> Self {
        Self {
            waiting,
            generation,
        }
    }

    pub(crate) fn suspend(&mut self, mut wait: InputWait) -> VmEvent {
        self.generation = self.generation.wrapping_add(1).max(1);
        wait.generation = self.generation;
        let event = wait.event();
        self.waiting = Some(wait);
        event
    }

    pub(crate) fn waiting(&self) -> Option<&InputWait> {
        self.waiting.as_ref()
    }

    pub(crate) fn resume_with_mouse(
        &mut self,
        generation: u64,
        submitted: Value,
        mouse: Option<&MouseInput>,
        allow_long_input_by_mouse: bool,
    ) -> Result<(InputKind, Value), InputError> {
        let wait = self.waiting.as_ref().ok_or(InputError {
            code: "E_INPUT_STATE",
            message: "VM is not waiting for input",
        })?;
        wait.validate()?;
        if wait.generation != generation {
            return Err(InputError {
                code: "E_INPUT_GENERATION",
                message: "stale input generation",
            });
        }
        if !wait.accept_input {
            return Err(InputError {
                code: "E_INPUT_FORCED_WAIT",
                message: "this timed wait cannot be ended by input",
            });
        }
        if mouse.is_some_and(|mouse| {
            !(wait.can_click || mouse.button == 3 && mouse.selected_text.is_some())
        }) {
            return Err(InputError {
                code: "E_INPUT_MOUSE",
                message: "this input wait does not accept mouse submission",
            });
        }
        let kind = wait.kind;
        let value = resolve_value(
            wait,
            submitted,
            mouse.is_some() && allow_long_input_by_mouse,
        )?;
        self.waiting = None;
        Ok((kind, value))
    }

    pub(crate) fn resume_primitive(&mut self, generation: u64) -> Result<(), InputError> {
        let wait = self.waiting.as_ref().ok_or(InputError {
            code: "E_INPUT_STATE",
            message: "VM is not waiting for input",
        })?;
        wait.validate()?;
        if wait.generation != generation {
            return Err(InputError {
                code: "E_INPUT_GENERATION",
                message: "stale input generation",
            });
        }
        if wait.kind != InputKind::PrimitiveMouseKey {
            return Err(InputError {
                code: "E_INPUT_KIND",
                message: "VM is not waiting for primitive mouse/key input",
            });
        }
        self.waiting = None;
        Ok(())
    }

    pub(crate) fn timeout(&mut self, generation: u64) -> Result<TimeoutResolution, InputError> {
        let wait = self.waiting.as_ref().ok_or(InputError {
            code: "E_INPUT_STATE",
            message: "VM is not waiting for input",
        })?;
        if wait.generation != generation {
            return Err(InputError {
                code: "E_INPUT_GENERATION",
                message: "stale input generation",
            });
        }
        wait.validate()?;
        if wait.timeout_ms.is_none() && wait.kind != InputKind::PrimitiveMouseKey {
            return Err(InputError {
                code: "E_INPUT_TIMEOUT",
                message: "this input wait has no timeout",
            });
        }
        let wait = self.waiting.take().expect("input wait checked above");
        Ok(TimeoutResolution {
            kind: wait.kind,
            default_value: wait.default_value,
            message: wait.timeout_message,
        })
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

fn resolve_value(
    wait: &InputWait,
    submitted: Value,
    preserve_mouse_value: bool,
) -> Result<Value, InputError> {
    let era_text = submitted.as_era_string();
    let text = era_text.to_string_lossy();
    let empty = text.is_empty();
    let value = match wait.kind {
        InputKind::Integer if empty => wait
            .default_value
            .clone()
            .filter(|_| wait.timeout_ms.is_none())
            .ok_or(InputError {
                code: "E_INPUT_VALUE",
                message: "INPUT requires a decimal integer",
            })?,
        InputKind::Integer if wait.one && !preserve_mouse_value => {
            let first = text.chars().next().unwrap_or_default();
            let value = first
                .to_digit(10)
                .filter(|_| first.is_ascii_digit())
                .ok_or(InputError {
                    code: "E_INPUT_ONE",
                    message: "ONEINPUT requires one decimal digit",
                })?;
            Value::Int(i64::from(value))
        }
        InputKind::Integer => {
            let value = match submitted {
                Value::Int(value) => Some(value),
                Value::Text(value) => value
                    .to_string_lossy()
                    .trim_matches(|value| matches!(value, '\t'..='\r' | ' '))
                    .parse()
                    .ok(),
                Value::Empty => None,
            }
            .ok_or(InputError {
                code: "E_INPUT_VALUE",
                message: "INPUT requires a decimal integer",
            })?;
            Value::Int(value)
        }
        InputKind::String if empty => wait
            .default_value
            .clone()
            .filter(|_| wait.timeout_ms.is_none())
            .unwrap_or_else(|| Value::String(String::new())),
        InputKind::String if wait.one && !preserve_mouse_value => Value::Text(
            brera_core::EraString::from_utf16(era_text.to_utf16().into_iter().take(1)),
        ),
        InputKind::AnyValue => text
            .trim()
            .parse()
            .map_or_else(|_| Value::Text(era_text.clone()), Value::Int),
        InputKind::String | InputKind::AnyKey => Value::Text(era_text),
        InputKind::EnterKey => Value::String(String::new()),
        InputKind::PrimitiveMouseKey => {
            return Err(InputError {
                code: "E_INPUT_KIND",
                message: "primitive mouse/key input requires a typed event",
            });
        }
    };
    if wait
        .allowed_values
        .as_ref()
        .is_some_and(|values| !values.contains(&value))
    {
        return Err(InputError {
            code: "E_BINPUT_VALUE",
            message: "input does not match a current-generation button",
        });
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use crate::{InputKind, Value};
    use brera_core::EraString;

    use super::{InputState, InputWait, MouseInput};

    #[test]
    fn need_input_omits_inactive_message_skip_stop_flag() {
        let event = InputWait::plain(InputKind::String, false).event();
        let wire = serde_json::to_value(event).unwrap();
        assert!(wire.get("stopMesskip").is_none());
    }

    #[test]
    fn empty_timed_submission_is_not_expiration() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::Integer, false);
        wait.timeout_ms = Some(1000);
        wait.default_value = Some(Value::Int(7));
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!()
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String(""), None, false)
                .unwrap_err()
                .code,
            "E_INPUT_VALUE"
        );
        assert_eq!(input.waiting().unwrap().generation, generation);
        assert_eq!(
            input.timeout(generation).unwrap().default_value,
            Some(Value::Int(7))
        );

        let mut wait = InputWait::plain(InputKind::String, false);
        wait.timeout_ms = Some(1000);
        wait.default_value = Some(Value::String("fallback"));
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!()
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String(""), None, false)
                .unwrap()
                .1,
            Value::String("")
        );

        let mut wait = InputWait::plain(InputKind::Integer, false);
        wait.default_value = Some(Value::Int(7));
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!()
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String(""), None, false)
                .unwrap()
                .1,
            Value::Int(7)
        );
    }

    #[test]
    fn advances_generations_and_rejects_stale_input() {
        let mut input = InputState::default();
        let first = input.suspend(InputWait::plain(InputKind::Integer, false));
        let generation = match first {
            crate::VmEvent::NeedInput { generation, .. } => generation,
            _ => unreachable!(),
        };
        let error = input
            .resume_with_mouse(generation + 1, Value::Int(7), None, false)
            .unwrap_err();
        assert_eq!(error.code, "E_INPUT_GENERATION");
        assert!(input.waiting().is_some());
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String("7"), None, false)
                .unwrap(),
            (InputKind::Integer, Value::Int(7))
        );
        assert!(input.waiting().is_none());
    }

    #[test]
    fn integer_input_uses_invariant_numeric_whitespace() {
        for text in ["42", " \t+42\u{b}\u{c}\r\n"] {
            let mut input = InputState::default();
            input.suspend(InputWait::plain(InputKind::Integer, false));
            let generation = input.waiting().unwrap().generation;
            assert_eq!(
                input
                    .resume_with_mouse(generation, Value::String(text), None, false)
                    .unwrap(),
                (InputKind::Integer, Value::Int(42)),
            );
        }
        for space in [
            '\u{85}', '\u{a0}', '\u{2003}', '\u{2028}', '\u{3000}', '\u{feff}',
        ] {
            for text in [format!("{space}1"), format!("1{space}")] {
                let mut input = InputState::default();
                input.suspend(InputWait::plain(InputKind::Integer, false));
                let generation = input.waiting().unwrap().generation;
                assert_eq!(
                    input
                        .resume_with_mouse(generation, Value::String(text), None, false)
                        .unwrap_err()
                        .code,
                    "E_INPUT_VALUE",
                );
                assert_eq!(input.waiting().unwrap().generation, generation);
            }
        }
    }

    #[test]
    fn enforces_current_button_values() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::String, false);
        wait.allowed_values = Some(vec![Value::String("yes")]);
        let event = input.suspend(wait);
        let generation = match event {
            crate::VmEvent::NeedInput { generation, .. } => generation,
            _ => unreachable!(),
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String("no"), None, false)
                .unwrap_err()
                .code,
            "E_BINPUT_VALUE"
        );
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String("yes"), None, false)
                .unwrap(),
            (InputKind::String, Value::String("yes"))
        );
    }

    #[test]
    fn button_input_validates_empty_and_default_values() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::Integer, false);
        wait.default_value = Some(Value::Int(0));
        wait.allowed_values = Some(vec![Value::Int(7)]);
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!();
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String(String::new()), None, false)
                .unwrap_err()
                .code,
            "E_BINPUT_VALUE"
        );

        let mut wait = InputWait::plain(InputKind::String, false);
        wait.allowed_values = Some(vec![Value::String("button")]);
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!();
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::String(String::new()), None, false)
                .unwrap_err()
                .code,
            "E_BINPUT_VALUE"
        );
    }

    #[test]
    fn validates_mouse_submission_against_the_wait_mode() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::String, false);
        wait.can_click = false;
        let event = input.suspend(wait);
        let crate::VmEvent::NeedInput { generation, .. } = event else {
            unreachable!()
        };
        let mouse = MouseInput {
            button: 1,
            modifiers: 0,
            map_color: -1,
            selected_text: None,
        };
        assert_eq!(
            input
                .resume_with_mouse(
                    generation,
                    Value::String(String::new()),
                    Some(&mouse),
                    false,
                )
                .unwrap_err()
                .code,
            "E_INPUT_MOUSE"
        );

        let mut wait = InputWait::plain(InputKind::String, false);
        wait.can_click = true;
        let event = input.suspend(wait);
        let crate::VmEvent::NeedInput { generation, .. } = event else {
            unreachable!()
        };
        assert_eq!(
            input
                .resume_with_mouse(
                    generation,
                    Value::String(String::new()),
                    Some(&mouse),
                    false,
                )
                .unwrap(),
            (InputKind::String, Value::String(String::new()))
        );
    }

    #[test]
    fn primitive_input_requires_its_typed_generation() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::PrimitiveMouseKey, false);
        wait.accept_input = false;
        let event = input.suspend(wait);
        let generation = match event {
            crate::VmEvent::NeedInput { generation, .. } => generation,
            _ => unreachable!(),
        };
        assert_eq!(
            input
                .resume_with_mouse(generation, Value::Int(1), None, false)
                .unwrap_err()
                .code,
            "E_INPUT_FORCED_WAIT"
        );
        assert_eq!(
            input.resume_primitive(generation + 1).unwrap_err().code,
            "E_INPUT_GENERATION"
        );
        input.resume_primitive(generation).unwrap();
        assert!(input.waiting().is_none());
    }

    #[test]
    fn resolves_timeout_and_clears_the_wait() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::Integer, false);
        wait.timeout_ms = Some(100);
        wait.default_value = Some(Value::Int(4));
        wait.timeout_message = Some("timeout".into());
        let event = input.suspend(wait);
        let generation = match event {
            crate::VmEvent::NeedInput { generation, .. } => generation,
            _ => unreachable!(),
        };
        let resolution = input.timeout(generation).unwrap();
        assert_eq!(resolution.default_value, Some(Value::Int(4)));
        assert_eq!(resolution.message.as_deref(), Some("timeout"));
        assert!(input.waiting().is_none());
    }

    #[test]
    fn rejects_timeout_for_untimed_wait_without_consuming_it() {
        let mut input = InputState::default();
        let event = input.suspend(InputWait::plain(InputKind::Integer, false));
        let crate::VmEvent::NeedInput { generation, .. } = event else {
            unreachable!();
        };
        let Err(error) = input.timeout(generation) else {
            panic!("untimed input accepted a timeout");
        };
        assert_eq!(error.code, "E_INPUT_TIMEOUT");
        assert_eq!(
            input.waiting().map(|wait| wait.generation),
            Some(generation)
        );
    }

    #[test]
    fn rejects_mismatched_timeout_default_without_consuming_wait() {
        let mut input = InputState::default();
        let mut wait = InputWait::plain(InputKind::Integer, false);
        wait.timeout_ms = Some(100);
        wait.default_value = Some(Value::Text(EraString::from("bad")));
        let crate::VmEvent::NeedInput { generation, .. } = input.suspend(wait) else {
            unreachable!();
        };
        assert_eq!(
            input.timeout(generation).unwrap_err().code,
            "E_INPUT_DEFAULT"
        );
        assert_eq!(
            input.waiting().map(|wait| wait.generation),
            Some(generation)
        );
    }
}
