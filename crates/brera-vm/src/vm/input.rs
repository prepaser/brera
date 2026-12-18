use super::*;

impl Vm {
    fn script_input_site(&self, kind: InputKind) -> Option<String> {
        if !matches!(kind, InputKind::Integer | InputKind::String) {
            return None;
        }
        Some(format!("script:{}:{}", self.current_function?, self.pc))
    }

    pub fn set_message_skip(&mut self, enabled: bool) {
        self.message_skip = enabled;
        if !enabled {
            self.set_macro_message_skip(false);
        }
    }

    pub fn set_macro_message_skip(&mut self, enabled: bool) {
        if enabled {
            self.macro_message_skip = true;
            self.macro_message_skip_stop_pending = false;
        } else if self.macro_message_skip {
            self.macro_message_skip = false;
            self.macro_message_skip_stop_pending = true;
        }
    }

    pub fn clear_macro_message_skip(&mut self) {
        self.macro_message_skip = false;
        self.macro_message_skip_stop_pending = false;
    }

    pub(super) fn suspend_input(&mut self, mut wait: InputWait) -> VmEvent {
        if wait.input_site.is_none() {
            wait.input_site = self.script_input_site(wait.kind);
        }
        if self.macro_message_skip_stop_pending {
            wait.stop_message_skip = true;
            self.macro_message_skip_stop_pending = false;
        }
        wait.animation_interval_ms = (wait.timeout_ms.is_none() && self.animation_interval_ms > 0)
            .then_some(u32::from(self.animation_interval_ms));
        if wait.display_time_remain
            && let Some(timeout_ms) = wait.timeout_ms
        {
            if !self.output.line_is_empty() {
                self.output.push(OutputOp::Newline);
            }
            self.output.push(OutputOp::SingleLine {
                text: format!("Remaining {:.1}", f64::from(timeout_ms) / 1000.0).into(),
            });
        }
        self.input.suspend(wait)
    }

    pub(super) fn suspend_system_input(&mut self, values: Vec<Value>, input_site: &str) -> VmEvent {
        self.suspend_system_input_with(Some(values), input_site)
    }

    pub(super) fn suspend_open_system_input(&mut self, input_site: &str) -> VmEvent {
        self.suspend_system_input_with(None, input_site)
    }

    fn suspend_system_input_with(
        &mut self,
        values: Option<Vec<Value>>,
        input_site: &str,
    ) -> VmEvent {
        let kind = if self.flow_input.string_mode {
            InputKind::String
        } else {
            InputKind::Integer
        };
        if self.flow_input.force_skip || (self.flow_input.allow_skip && self.message_skip) {
            self.result = self.flow_input.default_integer;
            if self.flow_input.string_mode {
                self.set_named_internal(
                    "RESULTS",
                    Value::String(self.flow_input.default_string.clone()),
                );
            }
        }
        let default_value = self.flow_input.enabled.then(|| {
            if self.flow_input.string_mode {
                Value::String(self.flow_input.default_string.clone())
            } else {
                Value::Int(self.flow_input.default_integer)
            }
        });
        self.system_input = true;
        self.suspend_input(InputWait {
            kind,
            one: false,
            generation: 0,
            input_site: Some(input_site.to_owned()),
            timeout_ms: None,
            default_value,
            display_time_remain: false,
            timeout_message: None,
            animation_interval_ms: None,
            can_click: self.flow_input.enabled,
            accept_buttons: true,
            accept_input: true,
            stop_message_skip: false,
            allowed_values: (kind == InputKind::Integer).then_some(values).flatten(),
        })
    }

    pub fn resume_input(&mut self, generation: u64, value: Value) -> Result<(), RuntimeFault> {
        self.resume_input_with_mouse_echo(generation, value, None, false)
    }

    pub fn resume_input_with_mouse(
        &mut self,
        generation: u64,
        value: Value,
        mouse: Option<MouseInput>,
    ) -> Result<(), RuntimeFault> {
        self.resume_input_with_mouse_echo(generation, value, mouse, false)
    }

    pub fn resume_input_with_mouse_echo(
        &mut self,
        generation: u64,
        value: Value,
        mouse: Option<MouseInput>,
        echo: bool,
    ) -> Result<(), RuntimeFault> {
        let submitted_text = echo.then(|| value.as_era_string());
        let (kind, value) = self
            .input
            .resume_with_mouse(
                generation,
                value,
                mouse.as_ref(),
                self.program.project_config.allow_long_input_by_mouse,
            )
            .map_err(|error| self.runtime_fault(error.code, error.message, Span::default()))?;
        self.set_macro_message_skip(false);
        let echo = echo.then(|| {
            submitted_text
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| value.as_era_string())
        });
        if self.system_input && kind == InputKind::String {
            self.set_named_internal("RESULTS", value);
            self.result = self.flow_input.default_integer;
        } else if self.system_input && kind == InputKind::Integer {
            self.result = value.as_int();
        } else {
            self.store_input_result(kind, value);
        }
        if let Some(mouse) = mouse {
            self.set_named_indexed("RESULT", 1, Value::Int(i64::from(mouse.button)));
            self.set_named_indexed("RESULT", 2, Value::Int(mouse.modifiers));
            if let Some(text) = mouse.selected_text {
                self.set_named_indexed("RESULT", 3, Value::Int(mouse.map_color));
                self.set_named_indexed("RESULTS", 1, Value::String(text));
            }
        }
        self.system_input = false;
        self.is_timeout = false;
        self.output.clear_button_generation();
        if let Some(text) = echo {
            if !self.output.line_is_empty() {
                self.output.push(OutputOp::Newline);
            }
            if !text.is_empty() {
                self.output
                    .extend([OutputOp::Text { text }, OutputOp::Newline]);
            }
        }
        Ok(())
    }

    pub fn resume_primitive_input(
        &mut self,
        generation: u64,
        input: PrimitiveInput,
    ) -> Result<(), RuntimeFault> {
        self.input
            .resume_primitive(generation)
            .map_err(|error| self.runtime_fault(error.code, error.message, Span::default()))?;
        self.set_macro_message_skip(false);
        self.store_host_results(&[
            i64::from(input.event_type),
            i64::from(input.value),
            i64::from(input.x),
            i64::from(input.y),
            i64::from(input.map_color),
            input.button_value,
        ]);
        if let Some(text) = input.button_text {
            self.set_named_internal("RESULTS", Value::String(text));
        }
        self.is_timeout = false;
        self.output.clear_button_generation();
        Ok(())
    }

    pub fn resume_timeout(&mut self, generation: u64) -> Result<(), RuntimeFault> {
        let display_time_remain = self
            .input
            .waiting()
            .filter(|wait| wait.generation == generation)
            .is_some_and(|wait| wait.display_time_remain);
        let resolution = self
            .input
            .timeout(generation)
            .map_err(|error| self.runtime_fault(error.code, error.message, Span::default()))?;
        self.set_macro_message_skip(false);
        if resolution.kind == InputKind::PrimitiveMouseKey {
            self.store_host_results(&[4, 0, 0, 0, 0, 0]);
        }
        let default_echo = resolution
            .default_value
            .as_ref()
            .map(Value::as_era_string)
            .filter(|text| !text.is_empty());
        if let Some(value) = resolution.default_value {
            if self.system_input && resolution.kind == InputKind::String {
                self.set_named_internal("RESULTS", value);
                self.result = self.flow_input.default_integer;
            } else if self.system_input && resolution.kind == InputKind::Integer {
                self.result = value.as_int();
            } else {
                self.store_input_result(resolution.kind, value);
            }
        }
        self.system_input = false;
        if display_time_remain {
            self.output.push(OutputOp::Clear { lines: 1 });
            if let Some(message) = resolution.message {
                self.output.push(OutputOp::SingleLine {
                    text: message.into(),
                });
            }
        } else if let Some(message) = resolution.message {
            self.output.extend([
                OutputOp::Text {
                    text: message.into(),
                },
                OutputOp::Newline,
            ]);
        }
        if let Some(text) = default_echo {
            self.output
                .extend([OutputOp::Text { text }, OutputOp::Newline]);
        }
        self.output.clear_button_generation();
        self.is_timeout = true;
        Ok(())
    }

    pub(super) fn store_input_result(&mut self, kind: InputKind, value: Value) {
        if matches!(
            kind,
            InputKind::EnterKey | InputKind::AnyKey | InputKind::PrimitiveMouseKey
        ) {
            return;
        }
        let name = match (&kind, &value) {
            (InputKind::Integer, _) | (InputKind::AnyValue, Value::Int(_)) => "RESULT",
            _ => "RESULTS",
        };
        if let Some(result) = self
            .program
            .variables
            .iter()
            .position(|value| value == name)
        {
            self.set_internal(result as u32, Vec::new(), value);
        }
    }

    pub(super) fn store_skipped_input_result(
        &mut self,
        kind: InputKind,
        value: Value,
        mouse_input: bool,
    ) {
        if !mouse_input {
            self.store_input_result(kind, value);
            return;
        }
        let name = if kind == InputKind::Integer {
            "RESULT"
        } else {
            "RESULTS"
        };
        if let Some(variable) = self.variable_ids.get(name).copied() {
            self.set_internal(variable, vec![1], value);
        }
    }
}
