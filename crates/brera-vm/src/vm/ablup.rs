use brera_core::Span;
use serde::{Deserialize, Serialize};

use super::{OutputOp, RuntimePhase, Value, Vm, VmEvent};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AblupTask {
    pub stage: AblupStage,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AblupStage {
    ShowJuel,
    WaitShowJuel,
    ShowSelect,
    WaitShowSelect,
    Input,
    DispatchInput,
    WaitAblup,
    WaitUserAblup,
}

impl Vm {
    pub(super) fn begin_ablup(&mut self, span: Span) {
        self.reset_system_execution(RuntimePhase::Ablup);
        self.ablup_task = Some(AblupTask {
            stage: AblupStage::ShowJuel,
            span,
        });
    }

    pub(super) fn advance_ablup(&mut self) -> Option<VmEvent> {
        loop {
            let task = self.ablup_task.as_ref()?;
            let stage = task.stage;
            let span = task.span;
            match stage {
                AblupStage::ShowJuel => {
                    self.set_ablup_stage(AblupStage::WaitShowJuel);
                    match self.start_system_function("SHOW_JUEL", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required ABLUP function was not started"),
                        Err(event) => return Some(event),
                    }
                }
                AblupStage::WaitShowJuel => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_ablup_stage(AblupStage::ShowSelect);
                }
                AblupStage::ShowSelect => {
                    self.set_ablup_stage(AblupStage::WaitShowSelect);
                    match self.start_system_function("SHOW_ABLUP_SELECT", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required ABLUP function was not started"),
                        Err(event) => return Some(event),
                    }
                }
                AblupStage::WaitShowSelect => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_ablup_stage(AblupStage::Input);
                }
                AblupStage::Input => {
                    self.set_ablup_stage(AblupStage::DispatchInput);
                    return Some(self.suspend_open_system_input("system:ablup-select"));
                }
                AblupStage::DispatchInput => {
                    let input = self.result;
                    if (0..100).contains(&input) {
                        let name = format!("ABLUP{input}");
                        if !self.function_ids.contains_key(&name) {
                            self.output.push(OutputOp::Clear { lines: 1 });
                            self.output.push(OutputOp::Reuse {
                                text: "無効な値です".into(),
                            });
                            self.set_ablup_stage(AblupStage::Input);
                            continue;
                        }
                        self.set_ablup_stage(AblupStage::WaitAblup);
                        match self.start_system_function(&name, false, false, span) {
                            Ok(true) => return None,
                            Ok(false) => unreachable!("known ABLUP function was not started"),
                            Err(event) => return Some(event),
                        }
                    } else {
                        self.set_named_internal("RESULT", Value::Int(input));
                        self.set_ablup_stage(AblupStage::WaitUserAblup);
                        match self.start_system_function("USERABLUP", true, false, span) {
                            Ok(true) => return None,
                            Ok(false) => unreachable!("required ABLUP function was not started"),
                            Err(event) => return Some(event),
                        }
                    }
                }
                AblupStage::WaitAblup | AblupStage::WaitUserAblup => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if self.output.last_line_is_temporary() {
                        if self.output.last_line_is_empty() {
                            self.output.push(OutputOp::Clear { lines: 2 });
                            self.output.push(OutputOp::Reuse {
                                text: "無効な値です".into(),
                            });
                        }
                        self.set_ablup_stage(AblupStage::Input);
                    } else {
                        self.set_ablup_stage(AblupStage::ShowJuel);
                    }
                }
            }
        }
    }

    fn set_ablup_stage(&mut self, stage: AblupStage) {
        if let Some(task) = &mut self.ablup_task {
            task.stage = stage;
        }
    }
}
