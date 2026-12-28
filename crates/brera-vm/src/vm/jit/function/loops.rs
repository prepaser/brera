use super::*;
use rows::RowKind;
use std::cell::Cell;

pub(super) const WINDOW: usize = 512;
const MAX_ROWS: usize = 16;
const ROW_DATA: usize = ROWS + 2 * MAX_ROWS;

#[derive(PartialEq, Eq)]
struct Row {
    id: VariableId,
    owner: Option<Index>,
    offset: i64,
    length: Option<usize>,
    kind: RowKind,
}

pub(super) struct CountedLoop {
    pub(super) induction: Slot,
    pub(super) header: usize,
    pub(super) exit: u32,
    current: usize,
    end: usize,
    step: usize,
    rows: Vec<Row>,
    adaptive: bool,
    window: Cell<Window>,
}

#[derive(Clone, Copy)]
struct Window {
    size: usize,
    scan: usize,
    expected: Option<i64>,
    history: [usize; 4],
    samples: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            size: 16,
            scan: 0,
            expected: None,
            history: [0; 4],
            samples: 0,
        }
    }
}

impl CountedLoop {
    pub(super) fn conflicts(&self, slot: Slot) -> bool {
        slot == self.induction
            || self.rows.iter().any(|row| {
                row.id == slot.id || row.owner.is_some_and(|index| index.depends_on(slot))
            })
    }

    pub(super) fn finished(&self, words: &[i64]) -> bool {
        let current = words[self.current];
        let end = words[self.end];
        let step = words[self.step];
        step == 0 || (step > 0 && current >= end) || (step < 0 && current <= end)
    }

    pub(super) fn iterations(&self, words: &[i64]) -> Option<u64> {
        (!self.finished(words)).then(|| {
            words[self.current]
                .abs_diff(words[self.end])
                .div_ceil(words[self.step].unsigned_abs())
        })
    }

    pub(super) fn prepare(&self, vm: &Vm, words: &mut Vec<i64>, mut limit: usize) -> Option<()> {
        let current = words[self.current];
        let step = words[self.step];
        if !self.rows.is_empty() {
            limit = limit.min(if self.adaptive {
                self.window.get().size
            } else {
                WINDOW
            });
            for row in &self.rows {
                if row.length.is_some() {
                    continue;
                }
                let owner = match row.owner {
                    Some(index) => Some(index.resolve(vm, &[])?),
                    None => None,
                };
                let (first, length) =
                    rows::available(vm, row.id, owner, current.wrapping_add(row.offset))?;
                limit = limit.min(match step {
                    1 => length - first,
                    -1 => first + 1,
                    _ => return None,
                });
            }
            let len = ROW_DATA + self.rows.len() * WINDOW + 1;
            if words.len() < len {
                words.resize(len, 0);
            }
        }
        for (index, row) in self.rows.iter().enumerate() {
            let base = ROW_DATA + index * WINDOW;
            let owner = match row.owner {
                Some(index) => Some(index.resolve(vm, &[])?),
                None => None,
            };
            if let Some(len) = row.length {
                rows::gather(vm, row.id, owner, 0, &mut words[base..base + len], row.kind)?;
                continue;
            }
            let reverse = step == -1;
            let mut first = current.wrapping_add(row.offset);
            if reverse {
                first = first.wrapping_sub((limit - 1) as i64);
            }
            let direct = if row.kind == RowKind::Integer {
                rows::direct(vm, row.id, owner, first, limit, reverse)
            } else {
                None
            };
            let (address, stride) = if let Some(direct) = direct {
                direct
            } else {
                let output = &mut words[base..base + limit];
                rows::gather(vm, row.id, owner, first, output, row.kind)?;
                if reverse {
                    output.reverse();
                }
                (
                    output.as_ptr() as usize as i64,
                    std::mem::size_of::<i64>() as i64,
                )
            };
            words[ROWS + 2 * index] = address;
            words[ROWS + 2 * index + 1] = stride;
        }
        if !self.rows.is_empty() {
            words[ROW_DATA + self.rows.len() * WINDOW] = current;
        }
        words[LIMIT] = limit as i64;
        Some(())
    }

    pub(super) fn committed(&self, words: &[i64]) {
        if !self.adaptive || self.rows.is_empty() {
            return;
        }
        let mut state = self.window.get();
        let initial = words[ROW_DATA + self.rows.len() * WINDOW];
        if state.expected != Some(initial) {
            state.scan = 0;
        }
        let used = words[TRACE] as usize;
        state.scan = state.scan.saturating_add(used).min(WINDOW);
        if words[RESULT] == 0 {
            let slot = state.samples % state.history.len();
            state.history[slot] = state.scan.max(1);
            state.samples = state.samples.saturating_add(1);
            let count = state.samples.min(state.history.len());
            let mut history = state.history;
            history[..count].sort_unstable();
            let mut estimate = history[(count - 1) / 2];
            if state.samples >= 4 {
                let n = state.samples;
                let recent = |age: usize| state.history[(n - 1 - age) % state.history.len()];
                if recent(0) == recent(2) && recent(1) == recent(3) {
                    estimate = recent(1);
                }
            }
            state.size = estimate.next_power_of_two().clamp(16, WINDOW);
            state.scan = 0;
            state.expected = None;
        } else {
            if used == words[LIMIT] as usize {
                state.size = (state.size * 4).min(WINDOW);
            }
            state.expected = Some(words[self.current]);
        }
        self.window.set(state);
    }
}

fn pure_condition(code: &ExprCode) -> bool {
    code.iter().all(|op| match op {
        ExprOp::Int(_)
        | ExprOp::String(_)
        | ExprOp::Load(_)
        | ExprOp::Unary(_)
        | ExprOp::Binary(_) => true,
        ExprOp::LoadIndexed(x) => x.indices.iter().all(pure_condition),
        _ => false,
    })
}

impl Builder<'_> {
    pub(super) fn row(
        &mut self,
        x: &IndexedExpr,
        owner: Option<Index>,
        key: Option<Index>,
        empty: bool,
        f: &mut Function,
    ) -> Option<()> {
        let id = x.variable;
        let kind = if empty {
            RowKind::Empty
        } else {
            RowKind::Integer
        };
        let (offset, length) = match key {
            Some(Index::Cell(_, offset)) => (offset, None),
            None => {
                let len = self.program.variable_layouts[id as usize].dimensions[0] as usize;
                if !(1..=WINDOW).contains(&len) {
                    return None;
                }
                self.expr(x.indices.last()?, f)?;
                f.instructions()
                    .local_tee(1)
                    .i64_const(len as i64)
                    .i64_ge_u()
                    .if_(BlockType::Empty)
                    .unreachable()
                    .end();
                (0, Some(len))
            }
            _ => return None,
        };
        if self
            .plan
            .writes
            .iter()
            .any(|(_, _, s)| s.id == id || owner.is_some_and(|i| i.depends_on(*s)))
        {
            return None;
        }
        let rows = &mut self.plan.counted.as_mut()?.rows;
        let row = Row {
            id,
            owner,
            offset,
            length,
            kind,
        };
        let i = match rows.iter().position(|r| *r == row) {
            Some(i) => i,
            None => {
                if rows.len() >= MAX_ROWS {
                    return None;
                }
                rows.push(row);
                rows.len() - 1
            }
        };
        if length.is_some() {
            f.instructions()
                .local_get(0)
                .local_get(1)
                .i32_wrap_i64()
                .i32_const(3)
                .i32_shl()
                .i32_add()
                .i64_load(address(ROW_DATA + i * WINDOW));
            return Some(());
        }
        load(f, ROWS + 2 * i);
        f.instructions().i32_wrap_i64();
        // The header counter is incremented before the body and bounded by LIMIT.
        load(f, TRACE);
        f.instructions().i64_const(1).i64_sub().i32_wrap_i64();
        load(f, ROWS + 2 * i + 1);
        f.instructions()
            .i32_wrap_i64()
            .i32_mul()
            .i32_add()
            .i64_load(address(0));
        Some(())
    }

    fn loop_setup(&mut self, pc: u32, prefix: bool) -> Option<u32> {
        let Instruction::JumpIfLoopEnd(test) = self.program.code.get(pc as usize)? else {
            return None;
        };
        let exit = test.target;
        if !(3..=MAX_STEPS).contains(&(exit.checked_sub(pc)? as usize)) {
            return None;
        }
        let last = exit - 1;
        let advance = last - 1;
        let Instruction::Add(add) = self.program.code.get(advance as usize)? else {
            return None;
        };
        if add.target != test.variable
            || !matches!(add.value.as_slice(), [ExprOp::Load(id)] if *id == test.step.variable)
            || !matches!(self.program.code.get(last as usize)?, Instruction::Jump { target, .. } if *target == pc)
            || (pc + 1..last).any(|index| self.metadata.for_header_steps.contains_key(&index))
        {
            return None;
        }
        let induction = self.slot(test.variable.variable, &test.variable.indices)?;
        let current = self.cell(induction)?;
        let end = self.cell(Slot::fixed(
            self.program,
            test.end.variable,
            &test.end.indices,
            false,
        )?)?;
        let step = self.cell(Slot::fixed(
            self.program,
            test.step.variable,
            &test.step.indices,
            false,
        )?)?;
        self.plan.counted = Some(CountedLoop {
            induction,
            header: self.plan.inputs.len(),
            exit,
            current,
            end,
            step,
            rows: Vec::new(),
            adaptive: prefix || (pc + 1..last).any(|index| matches!(self.program.code.get(index as usize), Some(Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. }) if *target == exit)),
            window: Cell::new(Window::default()),
        });
        self.plan.end = Some(pc);
        self.plan.branch = Some(exit);
        Some(exit)
    }

    pub(in crate::vm::jit) fn counted_prefix(&mut self, pc: u32) -> Option<Vec<u8>> {
        let last = self.loop_setup(pc, true)? - 1;
        let advance = last - 1;
        let mut f = numeric_function();
        f.instructions().loop_(BlockType::Empty);
        self.step(pc, &mut f)?;
        f.instructions().block(BlockType::Empty);
        let mut index = pc + 1;
        while index < advance {
            let Some(Instruction::JumpIfFalse {
                condition, target, ..
            }) = self.program.code.get(index as usize)
            else {
                break;
            };
            let direct = *target == advance;
            let paired = *target == index + 2
                && matches!(self.program.code.get(index as usize + 1), Some(Instruction::Jump { target, .. }) if *target == advance);
            if !direct && !paired {
                break;
            }
            if !pure_condition(condition) {
                break;
            }
            self.step(index, &mut f)?;
            self.expr(condition, &mut f)?;
            if !self.plan.entries.is_empty() || !self.plan.writes.is_empty() {
                return None;
            }
            if direct {
                f.instructions().i64_eqz().br_if(0);
                index += 1;
            } else {
                f.instructions().i64_eqz().if_(BlockType::Empty).else_();
                self.step(index + 1, &mut f)?;
                f.instructions().br(1).end();
                index += 2;
            }
        }
        if index == pc + 1 || index >= advance {
            return None;
        }
        // The first live iteration leaves the kernel at the start of its uncompiled body.
        self.plan.branch = Some(index);
        f.instructions().return_().end();
        let counter = self.step(advance, &mut f)?;
        self.advance(counter, &mut f)?;
        self.finish_loop(last, f)
    }

    fn advance(&mut self, counter: usize, f: &mut Function) -> Option<()> {
        let plan = self.plan.counted.as_ref()?;
        f.instructions().local_get(0);
        load(f, plan.current);
        load(f, plan.step);
        f.instructions().i64_add();
        let current = plan.current;
        self.plan.writes.push((counter, current, plan.induction));
        self.store_word(f, current);
        Some(())
    }

    fn finish_loop(&mut self, last: u32, mut f: Function) -> Option<Vec<u8>> {
        if !self.plan.entries.is_empty() && !self.metadata.frame_global_initializers.is_empty() {
            return None;
        }
        self.step(last, &mut f)?;
        load(&mut f, TRACE);
        load(&mut f, LIMIT);
        f.instructions()
            .i64_lt_u()
            .br_if(0)
            .end()
            .local_get(0)
            .i64_const(1)
            .i64_store(address(RESULT))
            .end();
        Some(module(&self.functions, &f))
    }

    pub(in crate::vm::jit) fn counted_loop(&mut self, pc: u32) -> Option<Vec<u8>> {
        let exit = self.loop_setup(pc, false)?;
        let last = exit - 1;
        let advance = last - 1;
        let Instruction::JumpIfLoopEnd(test) = self.program.code.get(pc as usize)? else {
            return None;
        };
        let advances = |index: u32| {
            let Some(Instruction::Add(add)) = self.program.code.get(index as usize) else {
                return false;
            };
            add.target == test.variable
                && matches!(add.value.as_slice(),[ExprOp::Load(id)] if *id==test.step.variable)
        };
        let mut branches = Branches::scan(self.program, pc + 1..last, Some(exit))?;
        let mut f = numeric_function();
        f.instructions().loop_(BlockType::Empty);
        self.step(pc, &mut f)?;
        branches.open(&mut f);
        let mut trace = super::trace::Trace::default();
        for index in pc + 1..=advance {
            if branches.targets.first() == Some(&index) {
                trace.split();
            }
            if !branches.enter(index, &mut f) {
                continue;
            }
            let op = self.program.code.get(index as usize)?;
            let straight = matches!(
                op,
                Instruction::Set(_) | Instruction::Add(_) | Instruction::Update(_)
            );
            let counter = trace.step(self, index, &mut f, straight)?;
            if advances(index) {
                if index != advance
                    && !matches!(self.program.code.get(index as usize+1)?, Instruction::Jump{target,..} if *target==exit)
                {
                    return None;
                }
                self.advance(counter, &mut f)?;
                continue;
            }
            match op {
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    self.expr(condition, &mut f)?;
                    f.instructions().i64_eqz();
                    if *target == exit {
                        f.instructions().if_(BlockType::Empty).return_().end();
                    } else {
                        f.instructions().br_if(branches.depth(*target)?);
                    }
                }
                Instruction::Jump { target, .. } => {
                    if *target == exit {
                        f.instructions().return_();
                    } else {
                        f.instructions().br(branches.depth(*target)?);
                    }
                }
                _ => self.assignment(None, op, counter, &mut f, false)?,
            }
        }
        self.finish_loop(last, f)
    }
}
