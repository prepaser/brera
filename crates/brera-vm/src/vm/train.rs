use brera_core::Span;
use serde::{Deserialize, Serialize};

use super::{InputKind, InputWait, OutputOp, RuntimePhase, Value, Vm, VmEvent};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainControl {
    pub commands: Vec<i64>,
    pub next: usize,
    pub active: bool,
    pub skip_print: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainTask {
    pub stage: TrainStage,
    pub visible: Vec<(i64, i64)>,
    pub scan_index: i64,
    pub scan_choice: i64,
    pub pending_command: Option<i64>,
    pub printed: i64,
    pub need_wait_to_event_com_end: bool,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrainStage {
    EventTrain,
    WaitEventTrain,
    Route,
    ShowStatus,
    WaitShowStatus,
    ScanCommands,
    WaitComAble,
    ShowUserCom,
    WaitShowUserCom,
    Input,
    DispatchInput,
    WaitUserCom,
    EventCom,
    WaitEventCom,
    Command,
    WaitCommand,
    SourceCheck,
    WaitSourceCheck,
    EventComEnd,
    WaitEventComEnd,
    CallTrainEnd,
    WaitCallTrainEnd,
}

impl Vm {
    pub(super) fn begin_train(&mut self, span: Span) -> Result<(), VmEvent> {
        self.call_stack.clear();
        self.pending_begin = None;
        self.data.reference_bindings.clear();
        self.data.reference_storage_bindings.clear();
        self.data.reference_storages.clear();
        self.set_current_function(None);
        self.pc = 0;
        self.halted = false;
        self.system_phase = RuntimePhase::Train;
        self.set_named_internal("ASSIPLAY", Value::Int(0));
        self.set_named_internal("PREVCOM", Value::Int(-1));
        self.set_named_internal("NEXTCOM", Value::Int(-1));
        for name in ["TFLAG", "TSTR"] {
            self.clear_system_variable(name);
        }
        for name in ["GOTJUEL", "TEQUIP", "EX", "PALAM", "SOURCE", "TCVAR"] {
            self.clear_system_variable(name);
        }
        for character in 0..self.data.character_count {
            self.reset_stain(i64::from(character), span)?;
        }
        self.train_task = Some(TrainTask {
            stage: TrainStage::EventTrain,
            visible: Vec::new(),
            scan_index: 0,
            scan_choice: 0,
            pending_command: None,
            printed: 0,
            need_wait_to_event_com_end: false,
            span,
        });
        Ok(())
    }

    pub(super) fn advance_train(&mut self) -> Option<VmEvent> {
        loop {
            let stage = self.train_task.as_ref()?.stage;
            let span = self.train_task.as_ref()?.span;
            match stage {
                TrainStage::EventTrain => {
                    self.set_train_stage(TrainStage::WaitEventTrain);
                    match self.start_system_function("EVENTTRAIN", false, true, span) {
                        Ok(true) => return None,
                        Ok(false) => self.set_train_stage(TrainStage::Route),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitEventTrain => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_train_stage(TrainStage::Route);
                }
                TrainStage::Route => {
                    let next = self.integer_variable("NEXTCOM");
                    if next >= 0 {
                        self.set_named_internal("SELECTCOM", Value::Int(next));
                        self.set_named_internal("NEXTCOM", Value::Int(0));
                        if let Some(task) = &mut self.train_task {
                            task.pending_command = Some(next);
                            task.stage = TrainStage::EventCom;
                        }
                    } else {
                        self.set_train_stage(TrainStage::ShowStatus);
                    }
                }
                TrainStage::ShowStatus => {
                    self.train_control.skip_print = self.train_control.active;
                    self.set_train_stage(TrainStage::WaitShowStatus);
                    match self.start_system_function("SHOW_STATUS", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required train function was not started"),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitShowStatus => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if let Some(task) = &mut self.train_task {
                        task.visible.clear();
                        task.scan_index = 0;
                        task.scan_choice = 0;
                        task.printed = 0;
                        task.stage = TrainStage::ScanCommands;
                    }
                }
                TrainStage::ScanCommands => {
                    let Some((index, name)) = self.next_train_name() else {
                        if !self.output.line_is_empty() {
                            self.output.push(OutputOp::Newline);
                        }
                        self.set_train_stage(TrainStage::ShowUserCom);
                        continue;
                    };
                    let choice = self.train_task.as_ref()?.scan_choice;
                    if let Some(task) = &mut self.train_task {
                        task.scan_choice += 1;
                        task.pending_command = Some(index);
                    }
                    let function = format!("COM_ABLE{index}");
                    if self.function_ids.contains_key(&function) {
                        self.set_train_stage(TrainStage::WaitComAble);
                        match self.start_system_function(&function, false, false, span) {
                            Ok(true) => return None,
                            Ok(false) => unreachable!("known COM_ABLE function was not started"),
                            Err(event) => return Some(event),
                        }
                    } else if self.program.project_config.com_able_default != 0 {
                        self.add_train_choice(choice, index, name);
                    }
                }
                TrainStage::WaitComAble => {
                    if self.system_callback_running() {
                        return None;
                    }
                    let command = self.train_task.as_ref()?.pending_command?;
                    let choice = self.train_task.as_ref()?.scan_choice - 1;
                    if self.result != 0 {
                        let name = self.train_name(command).unwrap_or_default();
                        self.add_train_choice(choice, command, name);
                    }
                    self.set_train_stage(TrainStage::ScanCommands);
                }
                TrainStage::ShowUserCom => {
                    self.set_train_stage(TrainStage::WaitShowUserCom);
                    match self.start_system_function("SHOW_USERCOM", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required train function was not started"),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitShowUserCom => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.train_control.skip_print = false;
                    self.clear_after_show_user_com();
                    self.set_train_stage(TrainStage::Input);
                }
                TrainStage::Input => {
                    if self.train_control.active {
                        let Some(command) = self
                            .train_control
                            .commands
                            .get(self.train_control.next)
                            .copied()
                        else {
                            self.set_train_stage(TrainStage::CallTrainEnd);
                            continue;
                        };
                        self.train_control.next += 1;
                        self.print_call_train_progress();
                        self.set_named_internal("RESULT", Value::Int(command));
                        self.result = command;
                        self.set_train_stage(TrainStage::DispatchInput);
                    } else {
                        self.set_train_stage(TrainStage::DispatchInput);
                        return Some(self.suspend_open_system_input("system:train-select"));
                    }
                }
                TrainStage::DispatchInput => {
                    let input = self.result;
                    let command =
                        if self.train_control.active {
                            self.train_task
                                .as_ref()?
                                .visible
                                .iter()
                                .any(|(_, command)| *command == input)
                                .then_some(input)
                        } else {
                            self.train_task.as_ref()?.visible.iter().find_map(
                                |(choice, command)| (*choice == input).then_some(*command),
                            )
                        };
                    if let Some(command) = command {
                        self.set_named_internal("SELECTCOM", Value::Int(command));
                        if let Some(task) = &mut self.train_task {
                            task.pending_command = Some(command);
                            task.stage = TrainStage::EventCom;
                        }
                    } else {
                        self.print_call_train_failure();
                        self.result = input;
                        self.set_named_internal("RESULT", Value::Int(input));
                        self.set_train_stage(TrainStage::WaitUserCom);
                        match self.start_system_function("USERCOM", true, false, span) {
                            Ok(true) => return None,
                            Ok(false) => unreachable!("required train function was not started"),
                            Err(event) => return Some(event),
                        }
                    }
                }
                TrainStage::WaitUserCom => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.finish_train_command();
                }
                TrainStage::EventCom => {
                    self.clear_system_variable("NOWEX");
                    self.set_train_stage(TrainStage::WaitEventCom);
                    match self.start_system_function("EVENTCOM", false, true, span) {
                        Ok(true) => return None,
                        Ok(false) => self.set_train_stage(TrainStage::Command),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitEventCom => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_train_stage(TrainStage::Command);
                }
                TrainStage::Command => {
                    let command = self.train_task.as_ref()?.pending_command?;
                    self.set_train_stage(TrainStage::WaitCommand);
                    match self.start_system_function(&format!("COM{command}"), true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required train command was not started"),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitCommand => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if self.result == 0 {
                        self.finish_train_command();
                    } else {
                        self.set_train_stage(TrainStage::SourceCheck);
                    }
                }
                TrainStage::SourceCheck => {
                    self.set_train_stage(TrainStage::WaitSourceCheck);
                    match self.start_system_function("SOURCE_CHECK", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required SOURCE_CHECK was not started"),
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitSourceCheck => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.clear_system_variable("SOURCE");
                    if let Some(task) = &mut self.train_task {
                        task.need_wait_to_event_com_end = true;
                    }
                    self.set_train_stage(TrainStage::EventComEnd);
                }
                TrainStage::EventComEnd => {
                    self.set_train_stage(TrainStage::WaitEventComEnd);
                    match self.start_system_function("EVENTCOMEND", false, true, span) {
                        Ok(true) => return None,
                        Ok(false) => continue,
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitEventComEnd => {
                    if self.system_callback_running() {
                        return None;
                    }
                    let final_call_train = self.train_control.active
                        && self.train_control.next >= self.train_control.commands.len();
                    if !self.train_control.active && self.output.last_line_is_temporary() {
                        self.take_train_event_com_end_wait();
                        self.finish_train_command();
                    } else if self.train_event_com_end_wait_pending() && final_call_train {
                        self.finish_train_command();
                    } else if self.take_train_event_com_end_wait() {
                        return Some(
                            self.suspend_input(InputWait::plain(InputKind::EnterKey, true)),
                        );
                    } else {
                        self.finish_train_command();
                    }
                }
                TrainStage::CallTrainEnd => {
                    self.train_control = TrainControl::default();
                    self.set_train_stage(TrainStage::WaitCallTrainEnd);
                    match self.start_system_function("CALLTRAINEND", false, false, span) {
                        Ok(true) => return None,
                        Ok(false) => continue,
                        Err(event) => return Some(event),
                    }
                }
                TrainStage::WaitCallTrainEnd => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if self.take_train_event_com_end_wait() {
                        return Some(
                            self.suspend_input(InputWait::plain(InputKind::EnterKey, true)),
                        );
                    }
                    self.set_train_stage(TrainStage::Route);
                }
            }
        }
    }

    pub(super) fn force_train_command(&mut self, command: i64, span: Span) -> Result<(), VmEvent> {
        let Some(task) = &self.train_task else {
            return Err(self.fault(
                "E_DOTRAIN_STATE",
                "DOTRAIN is only available inside the train system",
                span,
            ));
        };
        if !matches!(
            task.stage,
            TrainStage::WaitEventTrain
                | TrainStage::WaitShowStatus
                | TrainStage::WaitShowUserCom
                | TrainStage::WaitUserCom
                | TrainStage::WaitEventComEnd
        ) {
            return Err(self.fault(
                "E_DOTRAIN_STATE",
                "DOTRAIN is not available in the current train callback",
                span,
            ));
        }
        if command < 0 || command >= self.train_name_length() {
            return Err(self.fault(
                "E_DOTRAIN_RANGE",
                "DOTRAIN command is outside the TRAINNAME array",
                span,
            ));
        }
        self.train_control = TrainControl::default();
        self.call_stack.clear();
        self.pending_begin = None;
        self.data.reference_bindings.clear();
        self.data.reference_storage_bindings.clear();
        self.data.reference_storages.clear();
        self.pending_expressions.clear();
        self.set_current_function(None);
        self.pc = 0;
        self.clear_after_show_user_com();
        self.clear_system_variable("NOWEX");
        self.set_named_internal("SELECTCOM", Value::Int(command));
        if let Some(task) = &mut self.train_task {
            task.need_wait_to_event_com_end = false;
            task.pending_command = Some(command);
            task.stage = TrainStage::EventCom;
        }
        Ok(())
    }

    fn set_train_stage(&mut self, stage: TrainStage) {
        if let Some(task) = &mut self.train_task {
            task.stage = stage;
        }
    }

    fn print_call_train_progress(&mut self) {
        if self.skip_display || self.train_control.skip_print {
            return;
        }
        self.output.push(OutputOp::SingleLine {
            text: format!(
                "＜コマンド連続実行：{}/{}＞",
                self.train_control.next,
                self.train_control.commands.len()
            )
            .into(),
        });
    }

    fn print_call_train_failure(&mut self) {
        if !self.train_control.active || self.skip_display || self.train_control.skip_print {
            return;
        }
        self.output.push(OutputOp::SingleLine {
            text: "コマンドを実行できませんでした".into(),
        });
    }

    pub(super) fn clear_train_event_com_end_wait(&mut self) {
        if let Some(task) = &mut self.train_task {
            task.need_wait_to_event_com_end = false;
        }
    }

    fn train_event_com_end_wait_pending(&self) -> bool {
        self.train_task
            .as_ref()
            .is_some_and(|task| task.need_wait_to_event_com_end)
    }

    fn take_train_event_com_end_wait(&mut self) -> bool {
        let Some(task) = &mut self.train_task else {
            return false;
        };
        let need_wait = task.need_wait_to_event_com_end;
        task.need_wait_to_event_com_end = false;
        need_wait
    }

    fn next_train_name(&mut self) -> Option<(i64, String)> {
        let length = self.train_name_length();
        while self.train_task.as_ref()?.scan_index < length {
            let index = self.train_task.as_ref()?.scan_index;
            self.train_task.as_mut()?.scan_index += 1;
            if let Some(name) = self.train_name(index) {
                return Some((index, name));
            }
        }
        None
    }

    fn train_name_length(&self) -> i64 {
        self.variable_ids
            .get("TRAINNAME")
            .and_then(|variable| self.program.variable_layouts.get(*variable as usize))
            .and_then(|layout| layout.dimensions.first())
            .map_or(0, |length| i64::from(*length))
    }

    fn train_name(&self, index: i64) -> Option<String> {
        let variable = self.variable_ids.get("TRAINNAME").copied()?;
        let value = self.get(variable, &[index]).as_string();
        if !value.is_empty() {
            return Some(value);
        }
        self.initial_string_at(variable, index)
            .filter(|value| value.is_empty())
            .map(ToOwned::to_owned)
    }

    fn add_train_choice(&mut self, choice: i64, command: i64, name: String) {
        if let Some(task) = &mut self.train_task {
            task.visible.push((choice, command));
        }
        if self.train_control.active {
            return;
        }
        self.push_status_column(format!("{name}[{choice:>3}]"), true);
        if let Some(task) = &mut self.train_task {
            task.printed += 1;
            if self.program.project_config.print_c_per_line > 0
                && task.printed % self.program.project_config.print_c_per_line == 0
            {
                self.output.push(OutputOp::Newline);
            }
        }
    }

    fn finish_train_command(&mut self) {
        if !self.train_control.active && self.output.last_line_is_temporary() {
            if self.output.last_line_is_empty() {
                self.output.push(OutputOp::Clear { lines: 2 });
                self.output.push(OutputOp::Reuse {
                    text: "無効な値です".into(),
                });
            }
            self.clear_after_show_user_com();
            self.set_train_stage(TrainStage::Input);
        } else if self.train_control.active
            && self.train_control.next >= self.train_control.commands.len()
        {
            self.set_train_stage(TrainStage::CallTrainEnd);
        } else {
            self.set_train_stage(TrainStage::Route);
        }
    }

    fn clear_after_show_user_com(&mut self) {
        for name in ["UP", "DOWN", "LOSEBASE", "DOWNBASE", "CUP", "CDOWN"] {
            self.clear_system_variable(name);
        }
    }
}
