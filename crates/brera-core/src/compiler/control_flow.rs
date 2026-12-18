use brera_model::{SelectDispatchInstruction, SelectIntegerCase, SelectStringCase, TemporaryKind};

use crate::{
    Compiler, Diagnostic, ExprCode, Instruction, LocalLabel, NameMap, Span, VariableTarget,
    split_arguments,
};

use super::syntax::{split_case_comparison, split_case_range};

pub(super) struct IfBlock {
    pub(super) pending_false: Option<usize>,
    pub(super) exits: Vec<usize>,
}

pub(super) enum ConditionalCommand {
    If,
    Sif,
    ElseIf,
    Else,
    EndIf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LoopKind {
    For,
    Repeat,
    While,
    Do,
}

pub(super) enum LoopCommand {
    For,
    Next,
    Repeat,
    Rend,
    While,
    Wend,
    Do,
    Loop,
    Break,
    Continue,
}

pub(super) struct LoopBlock {
    pub(super) kind: LoopKind,
    pub(super) start: u32,
    pub(super) continue_target: u32,
    pub(super) condition: Option<usize>,
    pub(super) variable: Option<VariableTarget>,
    pub(super) step: Option<u32>,
    pub(super) breaks: Vec<usize>,
    pub(super) continues: Vec<usize>,
    pub(super) span: Span,
}

pub(super) struct PendingLabelJump {
    pub(super) instruction: usize,
    pub(super) label: String,
    pub(super) missing: MissingLabelBehavior,
    pub(super) span: Span,
}

#[derive(Clone, Copy)]
pub(super) enum MissingLabelBehavior {
    Error,
    Fallthrough,
    Catch,
}

pub(super) struct SelectBlock {
    pub(super) variable: u32,
    pub(super) dispatch: usize,
    pub(super) pending_false: Option<usize>,
    pub(super) exits: Vec<usize>,
    static_cases: Option<Vec<(StaticSelectValue, u32)>>,
    fallback: Option<u32>,
    pub(super) span: Span,
}

enum StaticSelectValue {
    Integer(i64),
    String(u32),
}

pub(super) enum SelectCommand {
    Start,
    Case,
    Else,
    End,
}

pub(super) struct TryCallBlock {
    pub(super) missing_jump: Option<usize>,
    pub(super) success_jump: Option<usize>,
    pub(super) span: Span,
}

pub(super) struct TryListCandidate {
    pub(super) name: ExprCode,
    pub(super) arguments: Vec<Option<ExprCode>>,
    pub(super) span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Structure {
    If { seen_else: bool },
    Select,
    Loop(LoopKind),
    Try,
}

#[derive(Default)]
pub(super) struct ControlFlowState {
    pub(super) function_id: u32,
    pub(super) temporary_ids: Vec<u32>,
    pub(super) skip_next: Option<usize>,
    pub(super) block_skip_until: usize,
    pub(super) loop_id: u32,
    pub(super) select_id: u32,
    pub(super) if_stack: Vec<IfBlock>,
    pub(super) loop_stack: Vec<LoopBlock>,
    pub(super) select_stack: Vec<SelectBlock>,
    pub(super) try_stack: Vec<TryCallBlock>,
    structure: Vec<Structure>,
    pub(super) labels: NameMap<String, u32>,
    pub(super) label_jumps: Vec<PendingLabelJump>,
}

impl ControlFlowState {
    pub(super) fn new(function_id: u32) -> Self {
        Self {
            function_id,
            ..Self::default()
        }
    }

    pub(super) fn check_structure(
        &mut self,
        command: crate::hir::HirCommand,
        span: Span,
    ) -> Option<Diagnostic> {
        use crate::commands::{
            control::ControlCommand as C,
            flow::{FlowCommand as F, MissingTarget},
        };
        use crate::hir::HirCommand::{Control, Flow};
        let error = |message| Some(Diagnostic::error("E_CONTROL_NESTING", message, span));
        let expected = match command {
            Control(C::If) => {
                self.structure.push(Structure::If { seen_else: false });
                return None;
            }
            Control(C::SelectCase) => {
                self.structure.push(Structure::Select);
                return None;
            }
            Control(C::For | C::Repeat | C::While | C::Do) => {
                let kind = match command {
                    Control(C::For) => LoopKind::For,
                    Control(C::Repeat) => LoopKind::Repeat,
                    Control(C::While) => LoopKind::While,
                    _ => LoopKind::Do,
                };
                self.structure.push(Structure::Loop(kind));
                return None;
            }
            Flow(F::Call(spec)) if spec.catches_missing => {
                self.structure.push(Structure::Try);
                return None;
            }
            Flow(F::Goto(spec)) if spec.missing == MissingTarget::Catch => {
                self.structure.push(Structure::Try);
                return None;
            }
            Control(C::Else | C::ElseIf) => {
                if let Some(Structure::If { seen_else }) = self.structure.last_mut() {
                    if *seen_else {
                        return Some(Diagnostic::warning(
                            "W_CONTROL_BRANCH_ORDER",
                            "ELSE or ELSEIF after ELSE cannot be selected",
                            span,
                        ));
                    }
                    *seen_else = matches!(command, Control(C::Else));
                } else if self
                    .structure
                    .iter()
                    .any(|item| matches!(item, Structure::If { .. }))
                {
                    return error("conditional branch crosses an open block");
                }
                return None;
            }
            Control(C::Case | C::CaseElse) => {
                if !matches!(self.structure.last(), Some(Structure::Select))
                    && self.structure.contains(&Structure::Select)
                {
                    return error("CASE crosses an open block");
                }
                return None;
            }
            Flow(F::Catch) => {
                if !matches!(self.structure.last(), Some(Structure::Try))
                    && self.structure.contains(&Structure::Try)
                {
                    return error("CATCH crosses an open block");
                }
                return None;
            }
            Control(C::EndIf) => self
                .structure
                .iter()
                .rposition(|item| matches!(item, Structure::If { .. })),
            Control(C::EndSelect) => self
                .structure
                .iter()
                .rposition(|item| *item == Structure::Select),
            Control(C::Next | C::Rend | C::Wend | C::Loop) => {
                let kind = match command {
                    Control(C::Next) => LoopKind::For,
                    Control(C::Rend) => LoopKind::Repeat,
                    Control(C::Wend) => LoopKind::While,
                    _ => LoopKind::Do,
                };
                self.structure
                    .iter()
                    .rposition(|item| *item == Structure::Loop(kind))
            }
            Flow(F::EndCatch) => self
                .structure
                .iter()
                .rposition(|item| *item == Structure::Try),
            _ => return None,
        };
        if let Some(index) = expected {
            if index + 1 != self.structure.len() {
                return error("closing command crosses an open block");
            }
            self.structure.pop();
        }
        None
    }

    pub(super) fn invalidate_select_dispatch(&mut self) {
        if let Some(block) = self.select_stack.last_mut() {
            block.static_cases = None;
        }
    }
}

pub(super) fn patch_conditional(code: &mut super::CodeBuffer, index: usize, target_pc: u32) {
    if let Instruction::JumpIfFalse { target, .. } = code[index].untracked_mut() {
        *target = target_pc;
    }
}

pub(super) fn scalar_target(variable: u32) -> VariableTarget {
    VariableTarget {
        variable,
        indices: Vec::new(),
    }
}

pub(super) fn patch_jump(code: &mut super::CodeBuffer, index: usize, target_pc: u32) {
    if let Instruction::Jump { target, .. } = code[index].untracked_mut() {
        *target = target_pc;
    }
}

pub(super) fn patch_try_missing(code: &mut super::CodeBuffer, index: usize, target_pc: u32) {
    match code[index].untracked_mut() {
        Instruction::Jump { target, .. } => *target = target_pc,
        Instruction::DynamicGoto { missing_target, .. } => *missing_target = Some(target_pc),
        Instruction::DynamicCall(value) => value.missing_target = Some(target_pc),
        _ => {}
    }
}

pub(super) fn patch_loop_end(code: &mut super::CodeBuffer, index: usize, target_pc: u32) {
    if let Instruction::JumpIfLoopEnd(value) = code[index].untracked_mut() {
        std::sync::Arc::make_mut(value).target = target_pc;
    }
}

pub(super) fn patch_loop_jumps(
    code: &mut super::CodeBuffer,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    exit: u32,
    continue_target: u32,
) {
    for index in breaks {
        patch_jump(code, index, exit);
    }
    for index in continues {
        patch_jump(code, index, continue_target);
    }
}

fn begin_select_branch(block: &mut SelectBlock, code: &mut super::CodeBuffer, span: Span) {
    if block.pending_false.is_some() {
        block.exits.push(code.len());
        code.push(Instruction::Jump {
            target: u32::MAX,
            span,
        });
    }
    if let Some(index) = block.pending_false.take() {
        let target = code.len() as u32;
        patch_conditional(code, index, target);
    }
}

impl Compiler {
    fn temporary_variable(&mut self, state: &mut ControlFlowState, mut name: String) -> u32 {
        name.push('\0');
        while self.variables.id(&name).is_some() {
            name.push('\0');
        }
        let variable = self.variables.intern(name);
        state.temporary_ids.push(variable);
        variable
    }

    fn condition_argument(
        &mut self,
        command: &str,
        argument: &str,
        span: Span,
    ) -> Option<ExprCode> {
        if argument.trim().is_empty() {
            self.diagnostics.push(Diagnostic::warning(
                if command == "ELSEIF" {
                    "W_ELSEIF_EMPTY"
                } else {
                    "W_ARGUMENT_DEFAULT"
                },
                format!("{command} requires an integer expression; using 0"),
                span,
            ));
            Some(smallvec::smallvec![crate::ExprOp::Int(0)])
        } else {
            self.expr(argument, span)
        }
    }

    fn recover_line_error(
        &mut self,
        code: &mut super::CodeBuffer,
        diagnostic_code: &str,
        span: Span,
    ) -> bool {
        if !self.project_config.runtime_flag("CompatiErrorLine") {
            return false;
        }
        let Some(index) = self.diagnostics.iter().rposition(|diagnostic| {
            diagnostic.severity == crate::Severity::Error
                && diagnostic.code == diagnostic_code
                && diagnostic.span == span
        }) else {
            return false;
        };
        let diagnostic = &mut self.diagnostics[index];
        let message = diagnostic.message.clone();
        diagnostic.severity = crate::Severity::Warning;
        diagnostic.code = "W_COMPAT_ERROR_LINE".into();
        diagnostic.message = format!("{message} will fail when executed");
        code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
            code: diagnostic_code.into(),
            message,
            checks: Vec::new(),
            span,
        })));
        true
    }

    fn static_case_values(text: &str, values: &[ExprCode]) -> Option<Vec<StaticSelectValue>> {
        let items = split_arguments(text)
            .into_iter()
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>();
        if items.len() != values.len()
            || items.iter().any(|item| {
                split_case_range(item).is_some() || split_case_comparison(item).is_some()
            })
        {
            return None;
        }
        values
            .iter()
            .map(|value| match value.as_slice() {
                [crate::ExprOp::Int(value)] => Some(StaticSelectValue::Integer(*value)),
                [crate::ExprOp::String(value)] => Some(StaticSelectValue::String(*value)),
                _ => None,
            })
            .collect()
    }

    fn compile_case_condition(
        &mut self,
        variable: u32,
        text: &str,
        span: Span,
    ) -> Option<(ExprCode, Vec<ExprCode>)> {
        let mut combined = crate::ExprCode::new();
        let mut values = Vec::new();
        for item in split_arguments(text) {
            let item = item.trim();
            if item.is_empty() {
                self.diagnostics.push(Diagnostic::warning(
                    "W_CASE_EMPTY",
                    "empty CASE entries are ignored",
                    span,
                ));
                continue;
            }
            let mut condition = if let Some((lower, upper)) = split_case_range(item) {
                let lower = self.expr(lower, span)?;
                let upper = self.expr(upper, span)?;
                let mut code: crate::ExprCode = smallvec::smallvec![crate::ExprOp::Load(variable)];
                code.extend(lower.clone());
                code.push(crate::ExprOp::Binary(crate::BinaryOp::GreaterEqual));
                let mut upper_condition = smallvec::smallvec![crate::ExprOp::Load(variable)];
                upper_condition.extend(upper.clone());
                upper_condition.push(crate::ExprOp::Binary(crate::BinaryOp::LessEqual));
                code.push(crate::ExprOp::LogicalAnd(Box::new(upper_condition)));
                values.extend([lower, upper]);
                code
            } else if let Some((operator, value)) = split_case_comparison(item) {
                let value = self.expr(value, span)?;
                let mut code: crate::ExprCode = smallvec::smallvec![crate::ExprOp::Load(variable)];
                code.extend(value.clone());
                code.push(crate::ExprOp::Binary(operator));
                values.push(value);
                code
            } else {
                let value = self.expr(item, span)?;
                let mut code: crate::ExprCode = smallvec::smallvec![crate::ExprOp::Load(variable)];
                code.extend(value.clone());
                code.push(crate::ExprOp::Binary(crate::BinaryOp::Equal));
                values.push(value);
                code
            };
            condition.shrink_to_fit();
            if combined.is_empty() {
                combined = condition;
            } else {
                combined.push(crate::ExprOp::LogicalOr(Box::new(condition)));
            }
        }
        if combined.is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_CASE_CONDITION",
                "CASE requires at least one condition",
                span,
            ));
            None
        } else {
            combined.shrink_to_fit();
            values.shrink_to_fit();
            Some((combined, values))
        }
    }

    pub(super) fn compile_conditional_command(
        &mut self,
        command: ConditionalCommand,
        argument: &str,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        match command {
            ConditionalCommand::If => {
                if let Some(condition) = self.condition_argument("IF", argument, span) {
                    let pending_false = code.len();
                    code.push(Instruction::JumpIfFalse {
                        condition,
                        target: u32::MAX,
                        span,
                    });
                    state.if_stack.push(IfBlock {
                        pending_false: Some(pending_false),
                        exits: Vec::new(),
                    });
                }
            }
            ConditionalCommand::Sif => {
                if let Some(condition) = self.condition_argument("SIF", argument, span) {
                    let index = code.len();
                    code.push(Instruction::JumpIfFalse {
                        condition,
                        target: u32::MAX,
                        span,
                    });
                    state.skip_next = Some(index);
                }
            }
            ConditionalCommand::ElseIf => {
                let Some(block) = state.if_stack.last_mut() else {
                    self.diagnostics.push(Diagnostic::warning(
                        "E_ELSEIF",
                        "ELSEIF without matching IF",
                        span,
                    ));
                    code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                        code: "E_SOURCE_LINE".into(),
                        message: "ELSEIF without matching IF".into(),
                        checks: Vec::new(),
                        span,
                    })));
                    return true;
                };
                self.recoverable_branch_spans
                    .insert(span, super::RecoverableBranchKind::ElseIf);
                block.exits.push(code.len());
                code.push(Instruction::Jump {
                    target: u32::MAX,
                    span,
                });
                if let Some(index) = block.pending_false.take() {
                    let target = code.len() as u32;
                    patch_conditional(code, index, target);
                }
                if let Some(condition) = self.condition_argument("ELSEIF", argument, span) {
                    block.pending_false = Some(code.len());
                    code.push(Instruction::JumpIfFalse {
                        condition,
                        target: u32::MAX,
                        span,
                    });
                }
            }
            ConditionalCommand::Else => {
                let Some(block) = state.if_stack.last_mut() else {
                    self.diagnostics.push(Diagnostic::warning(
                        "E_ELSE",
                        "ELSE without matching IF",
                        span,
                    ));
                    code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                        code: "E_SOURCE_LINE".into(),
                        message: "ELSE without matching IF".into(),
                        checks: Vec::new(),
                        span,
                    })));
                    return true;
                };
                block.exits.push(code.len());
                code.push(Instruction::Jump {
                    target: u32::MAX,
                    span,
                });
                if let Some(index) = block.pending_false.take() {
                    let target = code.len() as u32;
                    patch_conditional(code, index, target);
                }
            }
            ConditionalCommand::EndIf => {
                if let Some(block) = state.if_stack.pop() {
                    let target = code.len() as u32;
                    if let Some(index) = block.pending_false {
                        patch_conditional(code, index, target);
                    }
                    for index in block.exits {
                        patch_jump(code, index, target);
                    }
                } else {
                    self.diagnostics.push(Diagnostic::warning(
                        "E_ENDIF",
                        "ENDIF without matching IF",
                        span,
                    ));
                    code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                        code: "E_SOURCE_LINE".into(),
                        message: "ENDIF without matching IF".into(),
                        checks: Vec::new(),
                        span,
                    })));
                }
            }
        }
        true
    }

    pub(super) fn compile_select_command(
        &mut self,
        command: SelectCommand,
        argument: &str,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        match command {
            SelectCommand::Start => {
                if let Some(value) = self.expr(argument, span) {
                    let name = TemporaryKind::Select.name(state.function_id, state.select_id);
                    let variable = self.temporary_variable(state, name);
                    state.select_id += 1;
                    code.push(Instruction::SetInternal {
                        variable,
                        value,
                        span,
                    });
                    let dispatch = code.len();
                    code.push(Instruction::SelectDispatch(Box::new(
                        SelectDispatchInstruction {
                            variable,
                            integers: Vec::new(),
                            strings: Vec::new(),
                            fallback: dispatch as u32 + 1,
                            span,
                        },
                    )));
                    state.select_stack.push(SelectBlock {
                        variable,
                        dispatch,
                        pending_false: None,
                        exits: Vec::new(),
                        static_cases: Some(Vec::new()),
                        fallback: None,
                        span,
                    });
                }
            }
            SelectCommand::Case => {
                let Some(mut block) = state.select_stack.pop() else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CASE",
                        "CASE without matching SELECTCASE",
                        span,
                    ));
                    return false;
                };
                if block.fallback.is_some() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CASE_AFTER_ELSE",
                        "CASE cannot follow CASEELSE",
                        span,
                    ));
                    state.select_stack.push(block);
                    return false;
                }
                self.recoverable_branch_spans
                    .insert(span, super::RecoverableBranchKind::Case);
                begin_select_branch(&mut block, code, span);
                if let Some((condition, values)) =
                    self.compile_case_condition(block.variable, argument, span)
                {
                    let static_values = Self::static_case_values(argument, &values);
                    code.push(Instruction::ValidateCase {
                        variable: block.variable,
                        values,
                        span,
                    });
                    block.pending_false = Some(code.len());
                    code.push(Instruction::JumpIfFalse {
                        condition,
                        target: u32::MAX,
                        span,
                    });
                    let target = code.len() as u32;
                    match (&mut block.static_cases, static_values) {
                        (Some(cases), Some(values)) => {
                            cases.extend(values.into_iter().map(|value| (value, target)));
                        }
                        _ => block.static_cases = None,
                    }
                }
                state.select_stack.push(block);
            }
            SelectCommand::Else => {
                let Some(mut block) = state.select_stack.pop() else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CASEELSE",
                        "CASEELSE without matching SELECTCASE",
                        span,
                    ));
                    return false;
                };
                if block.fallback.is_some() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CASEELSE_DUPLICATE",
                        "SELECTCASE cannot contain more than one CASEELSE",
                        span,
                    ));
                    state.select_stack.push(block);
                    return false;
                }
                begin_select_branch(&mut block, code, span);
                block.fallback = Some(code.len() as u32);
                state.select_stack.push(block);
            }
            SelectCommand::End => {
                let Some(block) = state.select_stack.pop() else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_ENDSELECT",
                        "ENDSELECT without matching SELECTCASE",
                        span,
                    ));
                    return false;
                };
                let target = code.len() as u32;
                if let Some(index) = block.pending_false {
                    patch_conditional(code, index, target);
                }
                for index in block.exits {
                    patch_jump(code, index, target);
                }
                let dispatch = match code[block.dispatch].untracked_mut() {
                    Instruction::SelectDispatch(dispatch) => dispatch,
                    _ => unreachable!("SELECTCASE dispatch placeholder was replaced"),
                };
                if let Some(cases) = block.static_cases {
                    for (value, target) in cases {
                        match value {
                            StaticSelectValue::Integer(value) => {
                                dispatch.integers.push(SelectIntegerCase { value, target });
                            }
                            StaticSelectValue::String(value) => {
                                dispatch.strings.push(SelectStringCase { value, target });
                            }
                        }
                    }
                    dispatch.integers.sort_by_key(|case| case.value);
                    dispatch.integers.dedup_by_key(|case| case.value);
                    dispatch.strings.sort_by(|left, right| {
                        self.strings
                            .get(left.value)
                            .cmp(&self.strings.get(right.value))
                    });
                    dispatch.strings.dedup_by(|left, right| {
                        self.strings.get(left.value) == self.strings.get(right.value)
                    });
                    dispatch.fallback = block.fallback.unwrap_or(target);
                } else {
                    dispatch.fallback = block.dispatch as u32 + 1;
                }
            }
        }
        true
    }

    pub(super) fn compile_loop_command(
        &mut self,
        command: LoopCommand,
        argument: &str,
        arguments: &[String],
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        match command {
            LoopCommand::For => {
                if !(3..=4).contains(&arguments.len()) {
                    self.diagnostics.push(Diagnostic::error(
                        "E_FOR_ARGS",
                        "FOR requires variable, start, end, and optional step",
                        span,
                    ));
                    return false;
                }
                let Some(variable) = self.target(&arguments[0], span) else {
                    return true;
                };
                let end_name = TemporaryKind::ForEnd.name(state.function_id, state.loop_id);
                let step_name = TemporaryKind::ForStep.name(state.function_id, state.loop_id);
                let end = self.temporary_variable(state, end_name);
                let step = self.temporary_variable(state, step_name);
                state.loop_id += 1;
                let start = arguments[1].trim();
                let start = if start.is_empty() { "0" } else { start };
                if let Some(value) = self.expr(start, span) {
                    code.push(Instruction::Set(std::sync::Arc::new(
                        crate::SetInstruction {
                            target: variable.clone(),
                            value,
                            span,
                        },
                    )));
                }
                self.compile_set(end, &arguments[2], span, code);
                self.compile_set(
                    step,
                    arguments
                        .get(3)
                        .map(String::as_str)
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or("1"),
                    span,
                    code,
                );
                push_counted_loop(state, code, LoopKind::For, variable, end, step, span);
            }
            LoopCommand::Next => {
                self.close_counted_loop(LoopKind::For, span, &mut state.loop_stack, code)
            }
            LoopCommand::Repeat => {
                let variable = self.variables.intern_upper("COUNT");
                let end_name = TemporaryKind::RepeatEnd.name(state.function_id, state.loop_id);
                let step_name = TemporaryKind::RepeatStep.name(state.function_id, state.loop_id);
                let end = self.temporary_variable(state, end_name);
                let step = self.temporary_variable(state, step_name);
                state.loop_id += 1;
                self.compile_set(variable, "0", span, code);
                let argument = if argument.trim().is_empty() {
                    let _ = self.condition_argument("REPEAT", argument, span);
                    "0"
                } else {
                    argument
                };
                self.compile_set(end, argument, span, code);
                self.compile_set(step, "1", span, code);
                push_counted_loop(
                    state,
                    code,
                    LoopKind::Repeat,
                    scalar_target(variable),
                    end,
                    step,
                    span,
                );
            }
            LoopCommand::Rend => {
                self.close_counted_loop(LoopKind::Repeat, span, &mut state.loop_stack, code)
            }
            LoopCommand::While => {
                let start = code.len() as u32;
                let Some(condition) = self.condition_argument("WHILE", argument, span) else {
                    return false;
                };
                let condition_index = code.len();
                code.push(Instruction::JumpIfFalse {
                    condition,
                    target: u32::MAX,
                    span,
                });
                state.loop_stack.push(LoopBlock {
                    kind: LoopKind::While,
                    start,
                    continue_target: start,
                    condition: Some(condition_index),
                    variable: None,
                    step: None,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    span,
                });
            }
            LoopCommand::Wend => self.close_while(span, &mut state.loop_stack, code),
            LoopCommand::Do => {
                state.loop_stack.push(LoopBlock {
                    kind: LoopKind::Do,
                    start: code.len() as u32,
                    continue_target: 0,
                    condition: None,
                    variable: None,
                    step: None,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    span,
                });
            }
            LoopCommand::Loop => self.close_do(argument, span, &mut state.loop_stack, code),
            LoopCommand::Break => {
                let Some(block) = state.loop_stack.last_mut() else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_BREAK",
                        "BREAK outside a loop",
                        span,
                    ));
                    self.recover_line_error(code, "E_BREAK", span);
                    return true;
                };
                if let (Some(variable), Some(step)) = (&block.variable, block.step) {
                    code.push(Instruction::Add(Box::new(crate::AddInstruction {
                        target: variable.clone(),
                        value: smallvec::smallvec![crate::ExprOp::Load(step)],
                        span,
                    })));
                }
                block.breaks.push(code.len());
                code.push(Instruction::Jump {
                    target: u32::MAX,
                    span,
                });
            }
            LoopCommand::Continue => {
                let Some(block) = state.loop_stack.last_mut() else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_CONTINUE",
                        "CONTINUE outside a loop",
                        span,
                    ));
                    self.recover_line_error(code, "E_CONTINUE", span);
                    return true;
                };
                block.continues.push(code.len());
                code.push(Instruction::Jump {
                    target: u32::MAX,
                    span,
                });
            }
        }
        true
    }

    pub(super) fn finish_control_flow(
        &mut self,
        function_span: Span,
        state: ControlFlowState,
        code: &mut super::CodeBuffer,
    ) -> Vec<LocalLabel> {
        if let Some(index) = state.skip_next {
            self.diagnostics.push(Diagnostic::error(
                "E_SIF_MISSING_BODY",
                "SIF requires one following instruction",
                code[index].span(),
            ));
        }
        for block in state.if_stack {
            self.diagnostics.push(Diagnostic::error(
                "E_IF_UNCLOSED",
                "IF block is not closed",
                block
                    .pending_false
                    .map_or(function_span, |index| code[index].span()),
            ));
        }
        for block in state.loop_stack {
            self.diagnostics.push(Diagnostic::error(
                "E_LOOP_UNCLOSED",
                format!("{:?} loop is not closed", block.kind),
                block.span,
            ));
        }
        for block in state.select_stack {
            self.diagnostics.push(Diagnostic::error(
                "E_SELECT_UNCLOSED",
                "SELECTCASE block is not closed",
                block.span,
            ));
        }
        for block in state.try_stack {
            self.diagnostics.push(Diagnostic::error(
                "E_TRYCALL_UNCLOSED",
                "TRYC block is not closed",
                block.span,
            ));
        }
        for jump in state.label_jumps {
            if let Some(target) = state.labels.get(&jump.label) {
                patch_jump(code, jump.instruction, *target);
            } else {
                match jump.missing {
                    MissingLabelBehavior::Error => {
                        self.diagnostics.push(Diagnostic::warning(
                            "E_GOTO_UNKNOWN",
                            format!("unknown local label {}", jump.label),
                            jump.span,
                        ));
                        *code[jump.instruction].untracked_mut() =
                            Instruction::Fault(Box::new(crate::FaultInstruction {
                                code: "E_SOURCE_LINE".into(),
                                message: format!("unknown local label {}", jump.label),
                                checks: Vec::new(),
                                span: jump.span,
                            }));
                    }
                    MissingLabelBehavior::Fallthrough => {
                        patch_jump(code, jump.instruction, jump.instruction as u32 + 1);
                    }
                    MissingLabelBehavior::Catch => {}
                }
            }
        }
        let mut labels = state
            .labels
            .into_iter()
            .map(|(name, target)| LocalLabel { name, target })
            .collect::<Vec<_>>();
        labels.sort_by(|left, right| left.name.cmp(&right.name));
        labels
    }

    pub(super) fn compile_try_list(
        &mut self,
        kind: crate::commands::flow::TryListKind,
        candidates: Vec<TryListCandidate>,
        code: &mut super::CodeBuffer,
    ) {
        let mut candidate_instructions = Vec::with_capacity(candidates.len());
        let mut success_jumps = Vec::new();
        for candidate in candidates {
            let instruction = code.len();
            candidate_instructions.push(instruction);
            if kind == crate::commands::flow::TryListKind::Goto {
                code.push(Instruction::DynamicGoto {
                    name: Box::new(candidate.name),
                    optional: true,
                    missing_target: Some(u32::MAX),
                    span: candidate.span,
                });
            } else {
                code.push(Instruction::DynamicCall(Box::new(
                    crate::DynamicCallInstruction {
                        name: candidate.name,
                        arguments: candidate.arguments,
                        tail: kind == crate::commands::flow::TryListKind::Jump,
                        optional: true,
                        expression_only: false,
                        missing_target: Some(u32::MAX),
                        span: candidate.span,
                    },
                )));
                if kind == crate::commands::flow::TryListKind::Call {
                    success_jumps.push(code.len());
                    code.push(Instruction::Jump {
                        target: u32::MAX,
                        span: candidate.span,
                    });
                }
            }
        }
        let end = code.len() as u32;
        for (position, instruction) in candidate_instructions.iter().enumerate() {
            let next = candidate_instructions
                .get(position + 1)
                .map_or(end, |next| *next as u32);
            patch_try_missing(code, *instruction, next);
        }
        for jump in success_jumps {
            patch_jump(code, jump, end);
        }
    }

    pub(super) fn close_counted_loop(
        &mut self,
        expected: LoopKind,
        span: Span,
        loops: &mut Vec<LoopBlock>,
        code: &mut super::CodeBuffer,
    ) {
        let Some(mut block) = loops.pop() else {
            self.diagnostics.push(Diagnostic::error(
                "E_LOOP_END",
                "loop terminator without an opening loop",
                span,
            ));
            return;
        };
        if block.kind != expected {
            self.diagnostics.push(Diagnostic::error(
                "E_LOOP_MISMATCH",
                format!("{expected:?} terminator closes a {:?} loop", block.kind),
                span,
            ));
            loops.push(block);
            return;
        }
        let continue_target = code.len() as u32;
        block.continue_target = continue_target;
        let (Some(variable), Some(step)) = (block.variable, block.step) else {
            return;
        };
        code.push(Instruction::Add(Box::new(crate::AddInstruction {
            target: variable,
            value: smallvec::smallvec![crate::ExprOp::Load(step)],
            span,
        })));
        code.push(Instruction::Jump {
            target: block.start,
            span,
        });
        let exit = code.len() as u32;
        if let Some(index) = block.condition {
            patch_loop_end(code, index, exit);
        }
        patch_loop_jumps(code, block.breaks, block.continues, exit, continue_target);
    }

    pub(super) fn close_while(
        &mut self,
        span: Span,
        loops: &mut Vec<LoopBlock>,
        code: &mut super::CodeBuffer,
    ) {
        let Some(block) = loops.pop() else {
            self.diagnostics
                .push(Diagnostic::error("E_WEND", "WEND without WHILE", span));
            return;
        };
        if block.kind != LoopKind::While {
            self.diagnostics.push(Diagnostic::error(
                "E_LOOP_MISMATCH",
                format!("WEND closes a {:?} loop", block.kind),
                span,
            ));
            loops.push(block);
            return;
        }
        code.push(Instruction::Jump {
            target: block.start,
            span,
        });
        let exit = code.len() as u32;
        if let Some(index) = block.condition {
            patch_conditional(code, index, exit);
        }
        patch_loop_jumps(
            code,
            block.breaks,
            block.continues,
            exit,
            block.continue_target,
        );
    }

    pub(super) fn close_do(
        &mut self,
        condition: &str,
        span: Span,
        loops: &mut Vec<LoopBlock>,
        code: &mut super::CodeBuffer,
    ) {
        let Some(block) = loops.pop() else {
            self.diagnostics
                .push(Diagnostic::error("E_LOOP", "LOOP without DO", span));
            return;
        };
        if block.kind != LoopKind::Do {
            self.diagnostics.push(Diagnostic::error(
                "E_LOOP_MISMATCH",
                format!("LOOP closes a {:?} loop", block.kind),
                span,
            ));
            loops.push(block);
            return;
        }
        let continue_target = code.len() as u32;
        if let Some(condition) = self.condition_argument("LOOP", condition, span) {
            let exit_jump = code.len();
            code.push(Instruction::JumpIfFalse {
                condition,
                target: u32::MAX,
                span,
            });
            code.push(Instruction::Jump {
                target: block.start,
                span,
            });
            let exit = code.len() as u32;
            patch_conditional(code, exit_jump, exit);
        }
        let exit = code.len() as u32;
        patch_loop_jumps(code, block.breaks, block.continues, exit, continue_target);
    }
}

fn push_counted_loop(
    state: &mut ControlFlowState,
    code: &mut super::CodeBuffer,
    kind: LoopKind,
    variable: VariableTarget,
    end: u32,
    step: u32,
    span: Span,
) {
    let condition = code.len();
    code.push(Instruction::JumpIfLoopEnd(std::sync::Arc::new(
        crate::JumpIfLoopEndInstruction {
            variable: variable.clone(),
            end: scalar_target(end),
            step: scalar_target(step),
            target: u32::MAX,
            span,
        },
    )));
    state.loop_stack.push(LoopBlock {
        kind,
        start: condition as u32,
        continue_target: 0,
        condition: Some(condition),
        variable: Some(variable),
        step: Some(step),
        breaks: Vec::new(),
        continues: Vec::new(),
        span,
    });
}

#[cfg(test)]
mod tests {
    use crate::{ExprCode, Instruction, Span};

    use super::{patch_conditional, patch_jump, patch_loop_end, patch_try_missing};
    use crate::compiler::CodeBuffer;

    fn span() -> Span {
        Span {
            source: 0,
            line: 1,
            column: 1,
            length: 1,
        }
    }

    #[test]
    fn patches_each_typed_control_flow_target() {
        let mut code = CodeBuffer::new();
        code.push(Instruction::JumpIfFalse {
            condition: ExprCode::default(),
            target: 0,
            span: span(),
        });
        code.push(Instruction::Jump {
            target: 0,
            span: span(),
        });
        code.push(Instruction::JumpIfLoopEnd(std::sync::Arc::new(
            crate::JumpIfLoopEndInstruction {
                variable: super::scalar_target(0),
                end: super::scalar_target(1),
                step: super::scalar_target(2),
                target: 0,
                span: span(),
            },
        )));

        patch_conditional(&mut code, 0, 10);
        patch_jump(&mut code, 1, 20);
        patch_loop_end(&mut code, 2, 30);

        assert!(matches!(
            code[0],
            Instruction::JumpIfFalse { target: 10, .. }
        ));
        assert!(matches!(code[1], Instruction::Jump { target: 20, .. }));
        assert!(matches!(
            &code[2],
            Instruction::JumpIfLoopEnd(value) if value.target == 30
        ));
    }

    #[test]
    fn patches_all_try_missing_target_shapes() {
        let mut code = CodeBuffer::new();
        code.push(Instruction::Jump {
            target: 0,
            span: span(),
        });
        code.push(Instruction::DynamicGoto {
            name: Box::new(ExprCode::default()),
            optional: true,
            missing_target: None,
            span: span(),
        });
        code.push(Instruction::DynamicCall(Box::new(
            crate::DynamicCallInstruction {
                name: ExprCode::default(),
                arguments: Vec::new(),
                optional: true,
                expression_only: false,
                missing_target: None,
                tail: false,
                span: span(),
            },
        )));

        for index in 0..code.len() {
            patch_try_missing(&mut code, index, 42);
        }

        assert!(matches!(code[0], Instruction::Jump { target: 42, .. }));
        assert!(matches!(
            code[1],
            Instruction::DynamicGoto {
                missing_target: Some(42),
                ..
            }
        ));
        assert!(matches!(
            &code[2],
            Instruction::DynamicCall(value) if value.missing_target == Some(42)
        ));
    }

    #[test]
    fn patches_targets_across_code_buffer_chunks_after_truncation() {
        let mut code = CodeBuffer::new();
        for _ in 0..4097 {
            code.push(Instruction::JumpIfFalse {
                condition: ExprCode::default(),
                target: 0,
                span: span(),
            });
        }
        patch_conditional(&mut code, 4095, 11);
        patch_conditional(&mut code, 4096, 22);
        assert!(matches!(
            code[4095],
            Instruction::JumpIfFalse { target: 11, .. }
        ));
        assert!(matches!(
            code[4096],
            Instruction::JumpIfFalse { target: 22, .. }
        ));
        code.truncate(4096);
        code.push(Instruction::Jump {
            target: 0,
            span: span(),
        });
        patch_jump(&mut code, 4096, 33);
        assert!(matches!(code[4096], Instruction::Jump { target: 33, .. }));
    }
}
