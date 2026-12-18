use brera_core::{Span, SystemPhase};

use super::{
    CallFrame, DefaultTitleStage, ExpressionContinuation, FrameInitializationCall, OutputOp,
    PendingBegin, PendingExpression, RuntimePhase, SaveGameStage, SaveGameTask, Value, Vm, VmEvent,
    default_value, gamebase_version_text,
};

impl Vm {
    pub(super) fn shop_begin_is_from_normal(&self) -> bool {
        self.system_phase == RuntimePhase::Normal
    }

    pub(super) fn reset_system_execution(&mut self, phase: RuntimePhase) {
        self.set_macro_message_skip(false);
        self.call_stack.clear();
        self.pending_begin = None;
        self.data.reference_bindings.clear();
        self.data.reference_storage_bindings.clear();
        self.data.reference_storages.clear();
        self.set_current_function(None);
        self.pc = 0;
        self.halted = false;
        self.no_skip_depth = 0;
        self.system_phase = phase;
    }

    pub(super) fn start_system_function(
        &mut self,
        name: &str,
        required: bool,
        event: bool,
        span: Span,
    ) -> Result<bool, VmEvent> {
        let Some(function) = self.function_ids.get(name).copied() else {
            if required {
                return Err(self.fault(
                    "E_SYSTEM_FUNCTION",
                    &format!("required system function {name} is not defined"),
                    span,
                ));
            }
            return Ok(false);
        };
        let mut chain = if event {
            let Some(chain) = self
                .program
                .dispatch_chains
                .get(function as usize)
                .filter(|chain| !chain.is_empty())
                .cloned()
            else {
                return Err(self.fault(
                    "E_SYSTEM_FUNCTION",
                    &format!("system function {name} has no dispatch chain"),
                    span,
                ));
            };
            chain
        } else {
            vec![function]
        };
        let first = chain.remove(0);
        let Some(target) = self.program.function(first).cloned() else {
            return Err(self.fault(
                "E_SYSTEM_FUNCTION",
                &format!("system function {name} has an invalid id"),
                span,
            ));
        };
        if !target.callable {
            return Err(self.fault(
                "E_SYSTEM_FUNCTION",
                &format!("system function {name} was excluded after a compile error"),
                span,
            ));
        }
        if self.system_callback_running() {
            return Err(self.fault(
                "E_SYSTEM_STATE",
                "cannot start overlapping system callbacks",
                span,
            ));
        }
        if self.frame_has_suspending_initializer(first) {
            let initialization = FrameInitializationCall::Dispatch {
                function: first,
                caller_function: self.current_function,
                frame_state: Vec::new(),
                temporary_state: Vec::new(),
                return_pc: 0,
                event_dispatch: event,
                event_single: event && target.event_single,
                dispatch_remaining: chain.clone(),
                dispatch_terminal: false,
                expression_return_type: None,
            };
            if let Some(event) = self.reset_frame_variables_for_call(first, initialization)? {
                return Err(event);
            }
        } else {
            self.reset_frame_variables(Some(first))?;
        }
        self.call_stack.push(CallFrame {
            return_pc: 0,
            function: None,
            frame_state: Vec::new(),
            temporary_state: Vec::new(),
            tail_reference_sources: Vec::new(),
            event_dispatch: event,
            event_single: event && target.event_single,
            dispatch_remaining: chain,
            dispatch_terminal: false,
            expression_return_type: None,
        });
        self.set_current_function(Some(first));
        self.pc = target.entry;
        Ok(true)
    }

    pub(super) fn system_callback_running(&self) -> bool {
        self.current_function.is_some()
            || !self.call_stack.is_empty()
            || self.pending_expressions.iter().any(|pending| {
                matches!(
                    pending,
                    PendingExpression::Values {
                        continuation,
                        ..
                    } if matches!(
                        continuation.as_ref(),
                        ExpressionContinuation::FrameInitializer { .. }
                    )
                )
            })
    }

    pub(super) fn clear_system_variable(&mut self, name: &str) {
        let Some(variable) = self.variable_ids.get(name).copied() else {
            return;
        };
        let Some(layout) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .cloned()
        else {
            return;
        };
        self.invalidate_array_find_cache(variable);
        if let Some(value) = self.data.variables.get_mut(variable as usize) {
            *value = default_value(&layout);
        }
        if let Some(Some(values)) = self.data.dense_variables.get_mut(variable as usize) {
            values.fill(default_value(&layout));
            self.clear_dense_dirty(variable);
        }
        self.data.indexed_variables.remove_variable(variable);
        self.data.sparse_defaults.remove_variable(variable);
        self.data.sparse_variable_ids.remove(&variable);
    }
}

impl Vm {
    pub(super) fn apply_begin(&mut self, begin: PendingBegin) -> Option<VmEvent> {
        let PendingBegin {
            function,
            phase,
            shop_auto_save,
            span,
            ..
        } = begin;
        self.halted = false;
        self.default_title = None;
        self.save_game = None;
        if phase != SystemPhase::Train || self.no_skip_depth > 0 {
            self.skip_display = false;
        }
        self.no_skip_depth = 0;
        self.system_phase = match phase {
            SystemPhase::Title => RuntimePhase::Title,
            SystemPhase::Shop => RuntimePhase::Shop,
            SystemPhase::Train => RuntimePhase::Train,
            SystemPhase::Ablup => RuntimePhase::Ablup,
            SystemPhase::First | SystemPhase::AfterTrain | SystemPhase::TurnEnd => {
                RuntimePhase::Normal
            }
        };
        if phase != SystemPhase::Train && self.train_control.active {
            self.train_control = super::TrainControl {
                skip_print: true,
                ..super::TrainControl::default()
            };
            self.train_task = None;
            self.shop_task = None;
            self.ablup_task = None;
            self.call_stack.clear();
            self.data.reference_bindings.clear();
            self.data.reference_storage_bindings.clear();
            self.data.reference_storages.clear();
            self.set_current_function(None);
            self.pc = 0;
            if self.function_ids.contains_key("CALLTRAINEND") {
                self.pending_begin = Some(begin);
                return self
                    .start_system_function("CALLTRAINEND", true, false, span)
                    .err();
            }
            self.train_control = super::TrainControl::default();
        }
        if function.is_none() {
            self.train_task = None;
            self.shop_task = None;
            self.ablup_task = None;
            self.train_control = super::TrainControl::default();
            self.reset_system_execution(RuntimePhase::Title);
            self.default_title = Some(DefaultTitleStage::Render);
            return None;
        }
        if phase == SystemPhase::Title {
            self.system_phase = RuntimePhase::Normal;
        }
        if phase == SystemPhase::Train {
            self.shop_task = None;
            self.ablup_task = None;
            return match self.begin_train(span) {
                Ok(()) => self.advance_train(),
                Err(event) => Some(event),
            };
        }
        if phase == SystemPhase::Shop {
            self.train_task = None;
            self.ablup_task = None;
            self.train_control = super::TrainControl::default();
            self.begin_shop(span, shop_auto_save);
            return self.advance_shop();
        }
        if phase == SystemPhase::Ablup {
            self.train_task = None;
            self.shop_task = None;
            self.train_control = super::TrainControl::default();
            self.begin_ablup(span);
            return self.advance_ablup();
        }
        self.train_task = None;
        self.shop_task = None;
        self.ablup_task = None;
        self.call_stack.clear();
        self.data.reference_bindings.clear();
        self.data.reference_storage_bindings.clear();
        self.data.reference_storages.clear();
        self.set_current_function(None);
        self.pc = 0;
        let function = function.expect("non-default BEGIN has a function");
        let Some(mut chain) = self
            .program
            .dispatch_chains
            .get(function as usize)
            .filter(|chain| !chain.is_empty())
            .cloned()
        else {
            let Some(target) = self.program.function(function).cloned() else {
                return Some(self.fault("E_BEGIN", "invalid BEGIN function id", span));
            };
            let name = if target.source_name.is_empty() {
                &target.name
            } else {
                &target.source_name
            };
            if !target.callable && self.skipped_function(name) {
                return Some(self.fault(
                    "E_CALL_SKIPPED",
                    &format!(
                        "function {} was excluded after a compile error",
                        target.name
                    ),
                    span,
                ));
            }
            return Some(self.fault(
                "E_BEGIN",
                &format!("event handler {} has no dispatch chain", target.name),
                span,
            ));
        };
        let first = chain.remove(0);
        let Some(target) = self.program.function(first).cloned() else {
            return Some(self.fault("E_BEGIN", "invalid BEGIN function id", span));
        };
        if !target.callable {
            return Some(self.fault(
                "E_CALL_SKIPPED",
                &format!(
                    "function {} was excluded after a compile error",
                    target.name
                ),
                span,
            ));
        }
        if self.frame_has_suspending_initializer(first) {
            let initialization = FrameInitializationCall::Dispatch {
                function: first,
                caller_function: self.current_function,
                frame_state: Vec::new(),
                temporary_state: Vec::new(),
                return_pc: 0,
                event_dispatch: true,
                event_single: target.event_single,
                dispatch_remaining: chain.clone(),
                dispatch_terminal: true,
                expression_return_type: None,
            };
            match self.reset_frame_variables_for_call(first, initialization) {
                Ok(Some(event)) => return Some(event),
                Ok(None) => {}
                Err(event) => return Some(event),
            }
        } else if let Err(event) = self.reset_frame_variables(Some(first)) {
            return Some(event);
        }
        self.call_stack.push(CallFrame {
            return_pc: 0,
            function: None,
            frame_state: Vec::new(),
            temporary_state: Vec::new(),
            tail_reference_sources: Vec::new(),
            event_dispatch: true,
            event_single: target.event_single,
            dispatch_remaining: chain,
            dispatch_terminal: true,
            expression_return_type: None,
        });
        self.set_current_function(Some(first));
        self.pc = target.entry;
        None
    }

    pub(super) fn advance_default_title(&mut self) -> Option<VmEvent> {
        let stage = self.default_title?;
        let span = Span::default();
        match stage {
            DefaultTitleStage::Render => {
                self.system_phase = RuntimePhase::Title;
                self.reset_console_style();
                self.alignment = "CENTER".into();
                self.output.extend([
                    self.rule_op(),
                    OutputOp::Alignment {
                        value: "CENTER".into(),
                    },
                    OutputOp::SingleLine {
                        text: self.string_variable("GAMEBASE_TITLE").into(),
                    },
                ]);
                let version = self.integer_variable("GAMEBASE_VERSION");
                if version != 0 {
                    self.output.push(OutputOp::SingleLine {
                        text: gamebase_version_text(version).into(),
                    });
                }
                self.output.extend([
                    OutputOp::SingleLine {
                        text: self.string_variable("GAMEBASE_AUTHOR").into(),
                    },
                    OutputOp::SingleLine {
                        text: format!("({})", self.string_variable("GAMEBASE_YEAR")).into(),
                    },
                    OutputOp::Newline,
                    OutputOp::SingleLine {
                        text: self.string_variable("GAMEBASE_INFO").into(),
                    },
                    OutputOp::Alignment {
                        value: "LEFT".into(),
                    },
                    self.rule_op(),
                ]);
                self.alignment = "LEFT".into();
                for (value, label) in [
                    (0, self.program.project_config.title_menu_string0.clone()),
                    (1, self.program.project_config.title_menu_string1.clone()),
                ] {
                    self.output.push(OutputOp::Button {
                        label: format!("[{value}] {label}").into(),
                        value: Value::Int(value),
                    });
                    self.output.push(OutputOp::Newline);
                }
                self.default_title = Some(DefaultTitleStage::Select);
                Some(self.suspend_open_system_input("system:title-select"))
            }
            DefaultTitleStage::Select => match self.result {
                0 => {
                    self.default_title = None;
                    if let Err(event) = self.reset_data_variables() {
                        return Some(event);
                    }
                    let mut characters = vec![0];
                    let default = self.integer_variable("GAMEBASE_DEFAULTCHARA");
                    if default > 0 {
                        characters.push(default);
                    }
                    if let Err(event) = self.ensure_character_capacity(characters.len(), span) {
                        return Some(event);
                    }
                    for csv_no in characters {
                        if let Err(event) = self.add_character_from_csv_no(csv_no, span) {
                            return Some(event);
                        }
                    }
                    self.output.push(self.rule_op());
                    self.system_phase = RuntimePhase::Normal;
                    self.start_system_function("EVENTFIRST", true, true, span)
                        .err()
                }
                1 => {
                    if self.function_ids.contains_key("TITLE_LOADGAME") {
                        self.default_title = Some(DefaultTitleStage::CustomLoad);
                        self.start_system_function("TITLE_LOADGAME", false, false, span)
                            .err()
                    } else {
                        self.default_title = None;
                        self.save_game = Some(SaveGameTask {
                            save: false,
                            slots: Vec::new(),
                            next_slot: 0,
                            page: 0,
                            selected: None,
                            stage: SaveGameStage::ReadSlots,
                            caller_depth: 0,
                            opening: true,
                            span,
                        });
                        self.advance_save_game()
                    }
                }
                _ => {
                    self.output.push(OutputOp::Reuse {
                        text: "入力された値が正しくありません".into(),
                    });
                    self.default_title = Some(DefaultTitleStage::Select);
                    Some(self.suspend_open_system_input("system:title-select"))
                }
            },
            DefaultTitleStage::CustomLoad => {
                if self.system_callback_running() {
                    None
                } else {
                    self.default_title = Some(DefaultTitleStage::Render);
                    self.advance_default_title()
                }
            }
        }
    }
}
