use super::*;

pub(super) fn map_program_counter(
    current: &Program,
    candidate: &Program,
    function: u32,
    pc: u32,
    same_strings: bool,
    unchanged_code: &mut HashMap<u32, bool>,
) -> Option<u32> {
    let current_function = current.function(function)?;
    let candidate_function = candidate.function(function)?;
    if !valid_function_code(current, current_function)
        || !valid_function_code(candidate, candidate_function)
    {
        return None;
    }
    if pc == current_function.entry {
        return Some(candidate_function.entry);
    }
    if pc == current_function.end {
        return Some(candidate_function.end);
    }
    let previous = pc.checked_sub(1)?;
    if previous < current_function.entry || previous >= current_function.end {
        return None;
    }
    let span = current.code.get(previous as usize)?.span();
    let ordinal = current
        .code
        .iter_range(current_function.entry as usize..previous as usize + 1)
        .filter(|instruction| instruction.span() == span)
        .count();
    let exact = candidate
        .code
        .iter_range(candidate_function.entry as usize..candidate_function.end as usize)
        .enumerate()
        .filter(|(_, instruction)| instruction.span() == span)
        .nth(ordinal.saturating_sub(1))
        .map(|(offset, instruction)| (candidate_function.entry + offset as u32, instruction));
    let old = &current.code[previous as usize];
    let compatible = exact.filter(|(_, instruction)| {
        reload_instruction_matches(current, candidate, old, instruction, same_strings, false)
    });
    let context = ReloadContext {
        current,
        candidate,
        current_function,
        candidate_function,
        current_pc: previous,
        same_strings,
    };
    if let Some((index, instruction)) = compatible {
        let exact = index + 1;
        if reload_instruction_matches(current, candidate, old, instruction, same_strings, true)
            && *unchanged_code
                .entry(function)
                .or_insert_with(|| reload_function_code_matches(current, candidate, function))
        {
            return Some(exact);
        }
        return match context.find(true) {
            ContextMatches::One(found) if found == exact => Some(exact),
            ContextMatches::One(_) | ContextMatches::Many => None,
            ContextMatches::None => match context.find(false) {
                ContextMatches::One(found) if found != exact => None,
                ContextMatches::Many => None,
                ContextMatches::None if context.has_other_anchor(index) => None,
                _ => Some(exact),
            },
        };
    }
    match context.find(true) {
        ContextMatches::One(found) => Some(found),
        ContextMatches::Many => None,
        ContextMatches::None => match context.find(false) {
            ContextMatches::One(found) if !context.has_other_anchor(found - 1) => Some(found),
            _ => None,
        },
    }
}

fn reload_function_code_matches(current: &Program, candidate: &Program, function: u32) -> bool {
    let (Some(left), Some(right)) = (current.function(function), candidate.function(function))
    else {
        return false;
    };
    if !valid_function_code(current, left) || !valid_function_code(candidate, right) {
        return false;
    }
    if left.end - left.entry != right.end - right.entry {
        return false;
    }
    if std::ptr::eq(current, candidate) {
        return true;
    }
    current
        .code
        .iter_range(left.entry as usize..left.end as usize)
        .eq(candidate
            .code
            .iter_range(right.entry as usize..right.end as usize))
}

fn valid_function_code(program: &Program, function: &brera_core::Function) -> bool {
    function.entry <= function.end && function.end as usize <= program.code.len()
}

enum ContextMatches {
    None,
    One(u32),
    Many,
}

struct ReloadContext<'a> {
    current: &'a Program,
    candidate: &'a Program,
    current_function: &'a brera_core::Function,
    candidate_function: &'a brera_core::Function,
    current_pc: u32,
    same_strings: bool,
}

impl ReloadContext<'_> {
    fn has_other_anchor(&self, exact: u32) -> bool {
        (self.candidate_function.entry..self.candidate_function.end).any(|pc| {
            pc != exact
                && reload_instruction_matches(
                    self.current,
                    self.candidate,
                    &self.current.code[self.current_pc as usize],
                    &self.candidate.code[pc as usize],
                    self.same_strings,
                    false,
                )
        })
    }

    fn find(&self, strict: bool) -> ContextMatches {
        let mut found = None;
        for pc in self.candidate_function.entry..self.candidate_function.end {
            if self.matches(pc, strict) {
                if found.is_some() {
                    return ContextMatches::Many;
                }
                found = Some(pc + 1);
            }
        }
        found.map_or(ContextMatches::None, ContextMatches::One)
    }

    fn matches(&self, candidate_pc: u32, strict: bool) -> bool {
        if !reload_instruction_matches(
            self.current,
            self.candidate,
            &self.current.code[self.current_pc as usize],
            &self.candidate.code[candidate_pc as usize],
            self.same_strings,
            true,
        ) {
            return false;
        }
        const RADIUS: i64 = 4;
        let current_index = i64::from(self.current_pc - self.current_function.entry);
        let candidate_index = i64::from(candidate_pc - self.candidate_function.entry);
        let current_len = i64::from(self.current_function.end - self.current_function.entry);
        let candidate_len = i64::from(self.candidate_function.end - self.candidate_function.entry);
        (-RADIUS..=RADIUS)
            .filter(|offset| *offset != 0)
            .all(|offset| {
                let left = current_index + offset;
                let right = candidate_index + offset;
                if left < 0 || left >= current_len {
                    return true;
                }
                if right < 0 || right >= candidate_len {
                    return false;
                }
                reload_instruction_matches(
                    self.current,
                    self.candidate,
                    &self.current.code[(i64::from(self.current_function.entry) + left) as usize],
                    &self.candidate.code
                        [(i64::from(self.candidate_function.entry) + right) as usize],
                    self.same_strings,
                    strict,
                )
            })
    }
}

fn reload_instruction_matches(
    current: &Program,
    candidate: &Program,
    left: &Instruction,
    right: &Instruction,
    same_strings: bool,
    strict: bool,
) -> bool {
    let expressions = |left: &[ExprCode], right: &[ExprCode]| {
        left.len() == right.len()
            && left.iter().zip(right).all(|(left, right)| {
                reload_expression_matches(current, candidate, left, right, same_strings)
            })
    };
    let arguments = |left: &[Option<ExprCode>], right: &[Option<ExprCode>]| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| match (left, right) {
                    (Some(left), Some(right)) => {
                        reload_expression_matches(current, candidate, left, right, same_strings)
                    }
                    (None, None) => true,
                    _ => false,
                })
    };
    match (left, right) {
        (
            Instruction::Print {
                value: a,
                value_type: ta,
                plain: pa,
                newline: na,
                column: ca,
                kana: ka,
                default_color: da,
                ..
            },
            Instruction::Print {
                value: b,
                value_type: tb,
                plain: pb,
                newline: nb,
                column: cb,
                kana: kb,
                default_color: db,
                ..
            },
        ) => {
            !strict
                || (ta == tb
                    && pa == pb
                    && na == nb
                    && ca == cb
                    && ka == kb
                    && da == db
                    && reload_expression_matches(current, candidate, a, b, same_strings))
        }
        (
            Instruction::PrintValues {
                values: a,
                newline: na,
                kana: ka,
                default_color: da,
                ..
            },
            Instruction::PrintValues {
                values: b,
                newline: nb,
                kana: kb,
                default_color: db,
                ..
            },
        ) => !strict || (na == nb && ka == kb && da == db && expressions(a, b)),
        (
            Instruction::PrintSingle {
                values: a,
                value_type: ta,
                kana: ka,
                default_color: da,
                ..
            },
            Instruction::PrintSingle {
                values: b,
                value_type: tb,
                kana: kb,
                default_color: db,
                ..
            },
        ) => !strict || (ta == tb && ka == kb && da == db && expressions(a, b)),
        (
            Instruction::Call {
                function: a,
                tail: ta,
                arguments: aa,
                ..
            },
            Instruction::Call {
                function: b,
                tail: tb,
                arguments: ab,
                ..
            },
        ) => a == b && ta == tb && (!strict || arguments(aa, ab)),
        (Instruction::DynamicCall(a), Instruction::DynamicCall(b)) => {
            a.tail == b.tail
                && a.optional == b.optional
                && a.expression_only == b.expression_only
                && a.missing_target.is_some() == b.missing_target.is_some()
                && reload_dynamic_name_matches(current, candidate, &a.name, &b.name, same_strings)
                && (!strict || arguments(&a.arguments, &b.arguments))
        }
        (Instruction::ArrayCopy(a), Instruction::ArrayCopy(b)) => {
            !strict
                || (reload_expression_matches(
                    current,
                    candidate,
                    &a.source,
                    &b.source,
                    same_strings,
                ) && reload_expression_matches(
                    current,
                    candidate,
                    &a.destination,
                    &b.destination,
                    same_strings,
                ))
        }
        (
            Instruction::CallEvent { function: a, .. },
            Instruction::CallEvent { function: b, .. },
        ) => a == b,
        (
            Instruction::Begin {
                function: a,
                phase: pa,
                force: fa,
                ..
            },
            Instruction::Begin {
                function: b,
                phase: pb,
                force: fb,
                ..
            },
        ) => a == b && pa == pb && fa == fb,
        (
            Instruction::DefaultTitle { force: a, .. },
            Instruction::DefaultTitle { force: b, .. },
        ) => a == b,
        (
            Instruction::Input {
                string: sa,
                one: oa,
                buttons_only: ba,
                arguments: aa,
                ..
            },
            Instruction::Input {
                string: sb,
                one: ob,
                buttons_only: bb,
                arguments: ab,
                ..
            },
        ) => sa == sb && oa == ob && ba == bb && (!strict || expressions(aa, ab)),
        (
            Instruction::TimedInput {
                string: sa,
                one: oa,
                arguments: aa,
                ..
            },
            Instruction::TimedInput {
                string: sb,
                one: ob,
                arguments: ab,
                ..
            },
        ) => sa == sb && oa == ob && (!strict || expressions(aa, ab)),
        (
            Instruction::PrimitiveInput { timeout: a, .. },
            Instruction::PrimitiveInput { timeout: b, .. },
        ) => !strict || reload_expression_matches(current, candidate, a, b, same_strings),
        (Instruction::TimedWait(a), Instruction::TimedWait(b)) => {
            !strict
                || (reload_expression_matches(
                    current,
                    candidate,
                    &a.timeout,
                    &b.timeout,
                    same_strings,
                ) && reload_expression_matches(
                    current,
                    candidate,
                    &a.force,
                    &b.force,
                    same_strings,
                ))
        }
        (
            Instruction::Wait {
                any_key: aa,
                force: fa,
                ..
            },
            Instruction::Wait {
                any_key: ab,
                force: fb,
                ..
            },
        ) => aa == ab && fa == fb,
        (
            Instruction::TrackBuiltin { builtin: a, .. },
            Instruction::TrackBuiltin { builtin: b, .. },
        ) => a == b,
        (Instruction::SaveGame { save: a, .. }, Instruction::SaveGame { save: b, .. }) => a == b,
        (
            Instruction::Return {
                values: a,
                function_value: fa,
                ..
            },
            Instruction::Return {
                values: b,
                function_value: fb,
                ..
            },
        ) => fa == fb && (!strict || expressions(a, b)),
        (Instruction::CallTrain { count: a, .. }, Instruction::CallTrain { count: b, .. })
        | (Instruction::DoTrain { command: a, .. }, Instruction::DoTrain { command: b, .. }) => {
            !strict || reload_expression_matches(current, candidate, a, b, same_strings)
        }
        (Instruction::Set(a), Instruction::Set(b)) => {
            a.target.variable == b.target.variable
                && expressions(&a.target.indices, &b.target.indices)
                && (!strict
                    || reload_expression_matches(
                        current,
                        candidate,
                        &a.value,
                        &b.value,
                        same_strings,
                    ))
        }
        (
            Instruction::SetInternal {
                variable: a,
                value: va,
                ..
            },
            Instruction::SetInternal {
                variable: b,
                value: vb,
                ..
            },
        ) => {
            a == b
                && (!strict || reload_expression_matches(current, candidate, va, vb, same_strings))
        }
        (Instruction::InputAny { .. }, Instruction::InputAny { .. })
        | (Instruction::DebugClear { .. }, Instruction::DebugClear { .. })
        | (Instruction::HtmlPrintIslandClear { .. }, Instruction::HtmlPrintIslandClear { .. })
        | (Instruction::BreakButton { .. }, Instruction::BreakButton { .. })
        | (Instruction::LoadGlobal { .. }, Instruction::LoadGlobal { .. })
        | (Instruction::SaveGlobal { .. }, Instruction::SaveGlobal { .. })
        | (Instruction::GetTime { .. }, Instruction::GetTime { .. })
        | (Instruction::ResetGlobal { .. }, Instruction::ResetGlobal { .. })
        | (Instruction::ResetData { .. }, Instruction::ResetData { .. })
        | (Instruction::Restart { .. }, Instruction::Restart { .. })
        | (Instruction::UpdateCheck { .. }, Instruction::UpdateCheck { .. })
        | (Instruction::StopCallTrain { .. }, Instruction::StopCallTrain { .. })
        | (Instruction::Yield { .. }, Instruction::Yield { .. })
        | (Instruction::Halt { .. }, Instruction::Halt { .. }) => true,
        _ => {
            std::mem::discriminant(left) == std::mem::discriminant(right)
                && (!strict || (same_strings && left.span() == right.span() && left == right))
        }
    }
}

fn reload_dynamic_name_matches(
    current: &Program,
    candidate: &Program,
    left: &ExprCode,
    right: &ExprCode,
    same_strings: bool,
) -> bool {
    if reload_expression_matches(current, candidate, left, right, same_strings) {
        return true;
    }
    if !current.project_config.function_names_ignore_case() {
        return false;
    }
    let name = |program: &Program, code: &ExprCode| -> Option<String> {
        let id = match code.as_slice() {
            [ExprOp::String(id)] => *id,
            [
                ExprOp::String(empty),
                ExprOp::String(id),
                ExprOp::Binary(BinaryOp::Add),
            ] if program.strings.get(*empty as usize)?.is_empty() => *id,
            _ => return None,
        };
        Some(
            program
                .project_config
                .function_name_key_preserving_whitespace(program.strings.get(id as usize)?),
        )
    };
    name(current, left)
        .zip(name(candidate, right))
        .is_some_and(|(a, b)| a == b)
}

fn reload_expression_matches(
    current: &Program,
    candidate: &Program,
    left: &ExprCode,
    right: &ExprCode,
    same_strings: bool,
) -> bool {
    if same_strings {
        return left == right;
    }
    if left.len() != right.len() {
        return false;
    }
    let nested = |left: &ExprCode, right: &ExprCode| {
        reload_expression_matches(current, candidate, left, right, same_strings)
    };
    let list = |left: &[ExprCode], right: &[ExprCode]| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| nested(left, right))
    };
    left.iter()
        .zip(right)
        .all(|(left, right)| match (left, right) {
            (ExprOp::String(a), ExprOp::String(b))
            | (ExprOp::LiteralString(a), ExprOp::LiteralString(b))
            | (ExprOp::Utf16String(a), ExprOp::Utf16String(b)) => current
                .strings
                .get(*a as usize)
                .zip(candidate.strings.get(*b as usize))
                .is_some_and(|(a, b)| a == b),
            (ExprOp::Int(_), ExprOp::Int(_))
            | (ExprOp::Load(_), ExprOp::Load(_))
            | (ExprOp::Unary(_), ExprOp::Unary(_))
            | (ExprOp::Binary(_), ExprOp::Binary(_))
            | (ExprOp::TranslateAll { .. }, ExprOp::TranslateAll { .. }) => left == right,
            (ExprOp::LoadIndexed(a), ExprOp::LoadIndexed(b)) => {
                a.variable == b.variable && list(&a.indices, &b.indices)
            }
            (ExprOp::Builtin(a), ExprOp::Builtin(b)) => {
                a.builtin == b.builtin && list(&a.arguments, &b.arguments)
            }
            (ExprOp::Function(a), ExprOp::Function(b)) => {
                a.function == b.function
                    && a.arguments.len() == b.arguments.len()
                    && a.arguments
                        .iter()
                        .zip(&b.arguments)
                        .all(|(a, b)| match (a, b) {
                            (Some(a), Some(b)) => nested(a, b),
                            (None, None) => true,
                            _ => false,
                        })
            }
            (ExprOp::Format(a), ExprOp::Format(b)) => {
                a.left == b.left
                    && a.translate_all == b.translate_all
                    && a.numeric == b.numeric
                    && nested(&a.value, &b.value)
                    && nested(&a.width, &b.width)
            }
            (ExprOp::Ternary(a), ExprOp::Ternary(b)) => {
                nested(&a.yes, &b.yes) && nested(&a.no, &b.no)
            }
            (ExprOp::BinaryRightFirst(a), ExprOp::BinaryRightFirst(b)) => {
                a.operation == b.operation && nested(&a.left, &b.left)
            }
            (ExprOp::LogicalAnd(a), ExprOp::LogicalAnd(b))
            | (ExprOp::LogicalOr(a), ExprOp::LogicalOr(b))
            | (ExprOp::LogicalNand(a), ExprOp::LogicalNand(b))
            | (ExprOp::LogicalNor(a), ExprOp::LogicalNor(b)) => nested(a, b),
            _ => false,
        })
}

fn loop_header(program: &Program, function: u32, mut pc: usize) -> Option<[&Instruction; 3]> {
    let start = program.function(function)?.entry as usize;
    let mut previous = || loop {
        pc = pc.checked_sub(1)?;
        if pc < start {
            return None;
        }
        let instruction = program.code.get(pc)?;
        if !matches!(instruction, Instruction::TrackBuiltin { .. }) {
            return Some(instruction);
        }
    };
    let step = previous()?;
    let end = previous()?;
    let variable = previous()?;
    if !matches!(step, Instruction::Set(_))
        || !matches!(end, Instruction::Set(_))
        || !matches!(variable, Instruction::Set(_))
    {
        return None;
    }
    Some([variable, end, step])
}

fn loop_bindings_match(
    current: &Program,
    candidate: &Program,
    function: u32,
    left: usize,
    right: usize,
    same_strings: bool,
) -> bool {
    let Some(Instruction::JumpIfLoopEnd(a)) = current.code.get(left) else {
        return false;
    };
    let Some(Instruction::JumpIfLoopEnd(b)) = candidate.code.get(right) else {
        return false;
    };
    let target_matches = |a: &VariableTarget, b: &VariableTarget| {
        a.variable == b.variable
            && a.indices.len() == b.indices.len()
            && a.indices
                .iter()
                .zip(&b.indices)
                .all(|(a, b)| reload_expression_matches(current, candidate, a, b, same_strings))
    };
    target_matches(&a.variable, &b.variable)
        && target_matches(&a.end, &b.end)
        && target_matches(&a.step, &b.step)
        && loop_header(current, function, left)
            .zip(loop_header(candidate, function, right))
            .is_some_and(|(a, b)| {
                a.into_iter().zip(b).all(|(a, b)| {
                    reload_instruction_matches(current, candidate, a, b, same_strings, true)
                })
            })
}

pub(super) fn reload_loop_context_matches(
    current: &Program,
    candidate: &Program,
    function: u32,
    current_pc: u32,
    candidate_pc: u32,
    same_strings: bool,
) -> bool {
    fn active_loops(program: &Program, function: u32, pc: u32) -> Option<Vec<usize>> {
        let function = program.function(function)?;
        if !valid_function_code(program, function) {
            return None;
        }
        Some(
            (function.entry as usize..function.end as usize)
                .filter(|&index| {
                    matches!(
                        program.code.get(index),
                        Some(Instruction::JumpIfLoopEnd(test))
                            if (index as u32) < pc && pc < test.target
                    )
                })
                .collect(),
        )
    }
    let Some(left) = active_loops(current, function, current_pc) else {
        return false;
    };
    let Some(right) = active_loops(candidate, function, candidate_pc) else {
        return false;
    };
    left.len() == right.len()
        && left.into_iter().zip(right).all(|(left, right)| {
            loop_bindings_match(current, candidate, function, left, right, same_strings)
        })
}

pub(super) fn reload_initialized_loop_conflict(
    current: &Program,
    candidate: &Program,
    variables: &[Value],
    frames: &[CallFrame],
    same_strings: bool,
) -> Option<u32> {
    if current
        .functions
        .iter()
        .all(|function| function.labels.is_empty())
        && candidate
            .functions
            .iter()
            .all(|function| function.labels.is_empty())
    {
        return None;
    }
    let labelled = current
        .functions
        .iter()
        .filter(|function| {
            !function.labels.is_empty()
                || candidate
                    .function(function.id)
                    .is_some_and(|other| !other.labels.is_empty())
        })
        .flat_map(|function| function.temporary_variables.iter().copied())
        .collect::<HashSet<_>>();
    let mut steps = HashSet::new();
    let mut remember = |id: VariableId, value: &Value| {
        if !labelled.contains(&id) {
            return;
        }
        let Some(name) = current.variables.get(id as usize) else {
            return;
        };
        let initialized = if TemporaryKind::ForStep.matches_prefix(name) {
            !matches!(value, Value::Empty)
        } else if TemporaryKind::RepeatStep.matches_prefix(name) {
            !matches!(value, Value::Int(0))
        } else {
            false
        };
        if initialized {
            steps.insert(id);
        }
    };
    for function in &current.functions {
        for &id in &function.temporary_variables {
            if let Some(value) = variables.get(id as usize) {
                remember(id, value);
            }
        }
    }
    for state in frames.iter().flat_map(|frame| &frame.temporary_state) {
        remember(state.variable, &state.scalar);
    }
    if steps.is_empty() {
        return None;
    }
    let positions = |program: &Program| {
        let mut positions = HashMap::new();
        for function in &program.functions {
            if !function
                .temporary_variables
                .iter()
                .any(|id| steps.contains(id))
            {
                continue;
            }
            for pc in function.entry as usize..function.end as usize {
                if let Some(Instruction::JumpIfLoopEnd(test)) = program.code.get(pc)
                    && steps.contains(&test.step.variable)
                {
                    positions.insert(test.step.variable, (function.id, pc));
                }
            }
        }
        positions
    };
    let left = positions(current);
    let right = positions(candidate);
    let labels = |program: &Program| {
        program
            .functions
            .iter()
            .map(|function| {
                let mut labels = function
                    .labels
                    .iter()
                    .map(|label| label.target)
                    .collect::<Vec<_>>();
                labels.sort_unstable();
                labels
            })
            .collect::<Vec<_>>()
    };
    let old_labels = labels(current);
    let new_labels = labels(candidate);
    let has_label = |program: &Program, labels: &[Vec<u32>], function: u32, pc: usize| {
        let Some(Instruction::JumpIfLoopEnd(test)) = program.code.get(pc) else {
            return true;
        };
        let Some(labels) = labels.get(function as usize) else {
            return true;
        };
        let first = labels.partition_point(|&target| target <= pc as u32);
        labels
            .get(first)
            .is_some_and(|&target| target < test.target)
    };
    let mut ordered_steps = steps.into_iter().collect::<Vec<_>>();
    ordered_steps.sort_unstable();
    for step in ordered_steps {
        let Some(&(function, pc)) = left.get(&step) else {
            return Some(0);
        };
        let Some(&(target_function, target_pc)) = right.get(&step) else {
            return Some(function);
        };
        if function != target_function {
            return Some(function);
        }
        if (has_label(current, &old_labels, function, pc)
            || has_label(candidate, &new_labels, function, target_pc))
            && !loop_bindings_match(current, candidate, function, pc, target_pc, same_strings)
        {
            return Some(function);
        }
    }
    None
}
