use std::collections::HashMap;

use brera_core::{Instruction, Span};
use serde::{Deserialize, Serialize};

use super::{RuntimeFault, Vm, VmEvent};
use crate::DebugPauseReason;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugBreakpoint {
    pub id: u32,
    pub source: u32,
    pub line: u32,
    pub condition: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugBreakpointResolution {
    pub id: u32,
    pub resolved: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DebugCommand {
    Pause,
    Continue,
    StepInto,
    StepOver,
    StepOut,
}

#[derive(Clone)]
struct ResolvedBreakpoint {
    id: u32,
    condition: Option<String>,
}

#[derive(Clone, Copy)]
enum StepMode {
    Into { span: Span },
    Over { span: Span, depth: usize },
    Out { depth: usize },
}

#[derive(Clone, Default)]
pub(super) struct Debugger {
    configured: Vec<DebugBreakpoint>,
    breakpoints: HashMap<u32, Vec<ResolvedBreakpoint>>,
    pause_requested: bool,
    paused: bool,
    suppress_pc: Option<u32>,
    step: Option<StepMode>,
    last_event: Option<VmEvent>,
}

impl Vm {
    pub fn configure_debugger(
        &mut self,
        breakpoints: Vec<DebugBreakpoint>,
    ) -> Vec<DebugBreakpointResolution> {
        let debugger = self.debugger.get_or_insert_with(Debugger::default);
        debugger.configured = breakpoints.clone();
        debugger.breakpoints.clear();
        let mut resolutions = Vec::with_capacity(breakpoints.len());
        for breakpoint in breakpoints {
            let mut resolved = false;
            if breakpoint.enabled {
                for (pc, instruction) in self.program.code.iter().enumerate() {
                    let span = instruction.span();
                    if span.source == breakpoint.source
                        && span.line == breakpoint.line
                        && !matches!(instruction, Instruction::TrackBuiltin { .. })
                    {
                        debugger.breakpoints.entry(pc as u32).or_default().push(
                            ResolvedBreakpoint {
                                id: breakpoint.id,
                                condition: breakpoint.condition.clone(),
                            },
                        );
                        resolved = true;
                    }
                }
            }
            resolutions.push(DebugBreakpointResolution {
                id: breakpoint.id,
                resolved,
            });
        }
        resolutions
    }

    pub(super) fn configured_debugger_breakpoints(&self) -> Vec<DebugBreakpoint> {
        self.debugger
            .as_ref()
            .map_or_else(Vec::new, |debugger| debugger.configured.clone())
    }

    pub fn restore_debug_pause(&mut self, event: VmEvent) -> bool {
        let VmEvent::DebugPause {
            function,
            span,
            depth,
            ..
        } = &event
        else {
            return false;
        };
        let current_function = self
            .current_function
            .map_or_else(|| "<top>".into(), |id| self.function_name(id));
        if self.restore_event().is_some()
            || self
                .program
                .code
                .get(self.pc as usize)
                .map(Instruction::span)
                != Some(*span)
            || self.debug_depth() != *depth as usize
            || *function != current_function
        {
            return false;
        }
        let debugger = self.debugger.get_or_insert_with(Debugger::default);
        debugger.paused = true;
        debugger.last_event = Some(event);
        true
    }

    pub(super) fn paused_debug_event(&self) -> Option<VmEvent> {
        let debugger = self.debugger.as_ref().filter(|debugger| debugger.paused)?;
        debugger.last_event.clone()
    }

    pub fn debug_command(&mut self, command: DebugCommand) -> Result<(), RuntimeFault> {
        let span = self.current_debug_span();
        let depth = self.debug_depth();
        let debugger = self.debugger.get_or_insert_with(Debugger::default);
        match command {
            DebugCommand::Pause => debugger.pause_requested = true,
            DebugCommand::Continue => {
                debugger.paused = false;
                debugger.suppress_pc = Some(self.pc);
                debugger.step = None;
            }
            DebugCommand::StepInto | DebugCommand::StepOver | DebugCommand::StepOut => {
                if !debugger.paused {
                    return Err(self.runtime_fault(
                        "E_DEBUG_STATE",
                        "step requires a paused runtime",
                        span,
                    ));
                }
                debugger.paused = false;
                debugger.suppress_pc = Some(self.pc);
                debugger.step = Some(match command {
                    DebugCommand::StepInto => StepMode::Into { span },
                    DebugCommand::StepOver => StepMode::Over { span, depth },
                    DebugCommand::StepOut => StepMode::Out { depth },
                    _ => unreachable!(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn debug_pause_before(&mut self, pc: u32, span: Span) -> Option<VmEvent> {
        let (paused, last_event, suppressed, pause_requested, step, breakpoints) = {
            let debugger = self.debugger.as_mut()?;
            let values = (
                debugger.paused,
                debugger.last_event.clone(),
                debugger.suppress_pc.take() == Some(pc),
                debugger.pause_requested,
                debugger.step,
                debugger.breakpoints.get(&pc).cloned().unwrap_or_default(),
            );
            debugger.pause_requested = false;
            values
        };
        if paused {
            return last_event;
        }
        if suppressed {
            return None;
        }
        if !pause_requested && step.is_none() && breakpoints.is_empty() {
            return None;
        }
        let depth = self.debug_depth();
        let mut reason = pause_requested.then_some(DebugPauseReason::Pause);
        if reason.is_none()
            && step.is_some_and(|step| match step {
                StepMode::Into { span: start } => span != start,
                StepMode::Over {
                    span: start,
                    depth: start_depth,
                } => depth <= start_depth && span != start,
                StepMode::Out { depth: start_depth } => depth < start_depth,
            })
        {
            reason = Some(DebugPauseReason::Step);
        }
        let mut breakpoint_id = None;
        let mut fault = None;
        if reason.is_none() {
            for breakpoint in breakpoints {
                match breakpoint.condition.as_deref() {
                    None | Some("") => {
                        breakpoint_id = Some(breakpoint.id);
                        reason = Some(DebugPauseReason::Breakpoint);
                        break;
                    }
                    Some(condition) => match self.evaluate_expression(condition) {
                        Ok(value) if value.as_int() != 0 => {
                            breakpoint_id = Some(breakpoint.id);
                            reason = Some(DebugPauseReason::Breakpoint);
                            break;
                        }
                        Ok(_) => {}
                        Err(error) => {
                            breakpoint_id = Some(breakpoint.id);
                            fault = Some(Box::new(error));
                            reason = Some(DebugPauseReason::ConditionError);
                            break;
                        }
                    },
                }
            }
        }
        let reason = reason?;
        let event = VmEvent::DebugPause {
            reason,
            breakpoint_id,
            function: self
                .current_function
                .map_or_else(|| "<top>".into(), |function| self.function_name(function)),
            span,
            depth: depth as u32,
            fault,
        };
        let debugger = self.debugger.as_mut().expect("debugger exists");
        debugger.paused = true;
        debugger.step = None;
        debugger.last_event = Some(event.clone());
        Some(event)
    }

    fn current_debug_span(&self) -> Span {
        self.current_function
            .map(|function| self.frame_span(function, self.pc))
            .unwrap_or_default()
    }

    fn debug_depth(&self) -> usize {
        usize::from(self.current_function.is_some())
            + self
                .call_stack
                .iter()
                .filter(|frame| frame.function.is_some())
                .count()
    }
}
