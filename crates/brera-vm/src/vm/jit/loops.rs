use super::*;

const MAX_LOOP: u32 = 64;
const WORDS: usize = MAX_SLOTS + FIRST as usize - 1;
const BUDGET: u32 = 1;
const ITERATIONS: u32 = 2;
const TRACE: u32 = 3;
const CALLS: u32 = 4;
const LAST: u32 = 5;
const COST: u32 = 6;
const EXIT: u32 = 7;
const FIRST: u32 = 8;
const INDEX: u32 = FIRST + MAX_SLOTS as u32;
const SELECT: u32 = INDEX + 1;
const ARG0: u32 = SELECT + 1;
const ARG2: u32 = SELECT + 3;

enum Observation {
    Cold,
    Ready,
    Rejected(&'static str),
}

#[derive(Default)]
pub(super) struct Loops {
    hits: Vec<u8>,
    kernels: HashMap<u32, Kernel>,
}

impl Loops {
    pub(super) fn len(&self) -> usize {
        self.kernels.len()
    }

    fn observe(
        &mut self,
        program: &Program,
        metadata: &RuntimeMetadata,
        pc: u32,
    ) -> Result<Observation, JsValue> {
        if self.hits.is_empty() {
            self.hits.resize(program.code.len(), 0);
        }
        let hit = &mut self.hits[pc as usize];
        if *hit == DISABLED {
            return Ok(Observation::Cold);
        }
        if *hit < HOT {
            *hit += 1;
            if *hit < HOT {
                return Ok(Observation::Cold);
            }
            *hit = DISABLED;
            if self.kernels.len() >= MAX_KERNELS {
                return Ok(Observation::Rejected("loop cache limit"));
            }
            let Some((plan, bytes)) = lower(program, pc) else {
                return Ok(Observation::Rejected("loop body"));
            };
            if (pc + 1..pc + plan.cost).any(|index| metadata.for_header_steps.contains_key(&index))
            {
                return Ok(Observation::Rejected("nested loop"));
            }
            if !plan.calls.is_empty()
                && (!metadata.frame_global_initializers.is_empty()
                    || plan.slots.iter().any(|s| {
                        metadata.frame_global_variables.contains(&s.id)
                            || (program.variable_layouts[s.id as usize].dynamic
                                && !metadata.temporary_variables.contains(&s.id))
                    }))
            {
                return Ok(Observation::Rejected("loop call frame"));
            }
            if cfg!(feature = "vm-profile") {
                return Ok(Observation::Rejected("eligible loop"));
            }
            let run = compile(&bytes)?;
            self.kernels.insert(
                pc,
                Kernel {
                    plan,
                    run,
                    short_runs: 0,
                },
            );
            *hit = HOT;
        }
        Ok(Observation::Ready)
    }

    fn disable(&mut self, pc: u32) {
        self.hits[pc as usize] = DISABLED;
        self.kernels.remove(&pc);
    }
}

struct Kernel {
    plan: Plan,
    run: JsValue,
    short_runs: u8,
}

#[derive(Default)]
struct Plan {
    slots: Vec<Slot>,
    characters: Vec<(usize, Owner)>,
    writes: [u64; MAX_SLOTS],
    calls: Vec<(u64, u32)>,
    in_call: bool,
    ops: usize,
    indexed_reads: Vec<VariableId>,
    builtins: Vec<(u64, u32)>,
    bit: u64,
    cost: u32,
    exit: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Fixed(i64),
    Slot(Slot),
}

impl Plan {
    fn slot(&mut self, key: Slot, write: bool) -> Option<u32> {
        if write && self.indexed_reads.contains(&key.id) {
            return None;
        }
        let i = match self.slots.iter().position(|slot| *slot == key) {
            Some(i) => i,
            None => {
                let i = self.slots.len();
                if i == MAX_SLOTS {
                    return None;
                }
                self.slots.push(key);
                i
            }
        };
        if write {
            self.writes[i] |= self.bit;
        }
        Some(FIRST + i as u32)
    }

    fn fixed(
        &mut self,
        program: &Program,
        id: VariableId,
        indices: &[ExprCode],
        write: bool,
    ) -> Option<u32> {
        self.slot(Slot::fixed(program, id, indices, write)?, write)
    }

    fn target(&mut self, program: &Program, target: &VariableTarget, write: bool) -> Option<u32> {
        self.fixed(program, target.variable, &target.indices, write)
    }

    fn character(&mut self, program: &Program, x: &IndexedExpr) -> Option<u32> {
        let layout = program.variable_layouts.get(x.variable as usize)?;
        if self.in_call
            || !layout.character
            || layout.reference
            || layout.forbidden
            || layout.computed != ComputedVariable::None
            || layout.value_type != ValueType::Integer
            || layout.dimensions.len() != 1
            || x.indices.len() != 2
            || self
                .slots
                .iter()
                .enumerate()
                .any(|(i, s)| self.writes[i] != 0 && s.id == x.variable)
        {
            return None;
        }
        let owner = match x.indices[0].as_slice() {
            [ExprOp::Int(n)] => Owner::Fixed(*n),
            [ExprOp::Load(id)] => Owner::Slot(Slot::fixed(program, *id, &[], false)?),
            [ExprOp::LoadIndexed(index)] => {
                Owner::Slot(Slot::fixed(program, index.variable, &index.indices, false)?)
            }
            _ => return None,
        };
        let [ExprOp::Int(index)] = x.indices[1].as_slice() else {
            return None;
        };
        if !(0..i64::from(layout.dimensions[0])).contains(index) {
            return None;
        }
        let slot = Slot {
            id: x.variable,
            index: Some(*index),
        };
        if !self.indexed_reads.contains(&x.variable) {
            self.indexed_reads.push(x.variable);
        }
        let word = self.slot(slot, false)?;
        let pos = (word - FIRST) as usize;
        if let Some((_, existing)) = self.characters.iter().find(|(i, _)| *i == pos) {
            if *existing != owner {
                return None;
            }
        } else {
            self.characters.push((pos, owner));
        }
        Some(word)
    }

    fn emit(&mut self, program: &Program, code: &ExprCode, f: &mut Function) -> Option<()> {
        self.ops += code.len();
        if self.ops > 256 || code.len() > 64 {
            return None;
        }
        for op in code {
            match op {
                ExprOp::Load(id) => {
                    f.instruction(&Op::LocalGet(self.fixed(program, *id, &[], false)?));
                }
                ExprOp::LoadIndexed(x) => {
                    if let Some(slot) = Slot::fixed(program, x.variable, &x.indices, false) {
                        f.instruction(&Op::LocalGet(self.slot(slot, false)?));
                        continue;
                    }
                    let layout = program.variable_layouts.get(x.variable as usize)?;
                    if layout.character {
                        f.instruction(&Op::LocalGet(self.character(program, x)?));
                        continue;
                    }
                    if layout.reference
                        || layout.forbidden
                        || layout.computed != ComputedVariable::None
                        || layout.value_type != ValueType::Integer
                        || layout.dimensions.len() != 1
                        || x.indices.len() != 1
                        || self
                            .slots
                            .iter()
                            .enumerate()
                            .any(|(i, s)| self.writes[i] != 0 && s.id == x.variable)
                        || x.indices[0]
                            .iter()
                            .any(|op| matches!(op, ExprOp::LoadIndexed(_) | ExprOp::Function(_)))
                    {
                        return None;
                    }
                    let length = layout.dimensions[0] as usize;
                    if length == 0 || length > MAX_SLOTS {
                        return None;
                    }
                    if !self.indexed_reads.contains(&x.variable) {
                        self.indexed_reads.push(x.variable);
                    }
                    let mut elements = SmallVec::<[u32; MAX_SLOTS]>::new();
                    for i in 0..length {
                        elements.push(self.slot(
                            Slot {
                                id: x.variable,
                                index: Some(i as i64),
                            },
                            false,
                        )?);
                    }
                    self.emit(program, &x.indices[0], f)?;
                    f.instructions()
                        .local_tee(INDEX)
                        .i64_const(length as i64)
                        .i64_ge_u()
                        .if_(BlockType::Empty)
                        .unreachable()
                        .end()
                        .local_get(elements[0])
                        .local_set(SELECT);
                    for (i, slot) in elements.iter().enumerate().skip(1) {
                        f.instructions()
                            .local_get(*slot)
                            .local_get(SELECT)
                            .local_get(INDEX)
                            .i64_const(i as i64)
                            .i64_eq()
                            .select()
                            .local_set(SELECT);
                    }
                    f.instructions().local_get(SELECT);
                }
                ExprOp::Function(call) if !self.in_call => self.inline(program, call, f)?,
                ExprOp::Builtin(b) => {
                    for arg in &b.arguments {
                        self.emit(program, arg, f)?;
                    }
                    builtins::emit(b.builtin, b.arguments.len(), ARG0, f)?;
                    self.builtins.push((self.bit, b.builtin));
                }
                _ => numeric_op(op, ARG0, f, |arm, f| {
                    let before = (self.builtins.len(), self.calls.len());
                    self.emit(program, arm, f)?;
                    (before == (self.builtins.len(), self.calls.len())).then_some(())
                })?,
            }
        }
        Some(())
    }

    fn inline(&mut self, program: &Program, call: &FunctionExpr, f: &mut Function) -> Option<()> {
        let fun = program.function(call.function)?;
        if !fun.callable
            || fun.event
            || fun.return_type != Some(ValueType::Integer)
            || fun.parameters.len() != call.arguments.len()
            || fun.parameters.len() > 8
            || !fun.temporary_variables.is_empty()
            || fun.end != fun.entry + 2
            || fun.local_variables.iter().any(|&id| {
                let l = &program.variable_layouts[id as usize];
                l.dynamic || l.reference
            })
        {
            return None;
        }
        let Instruction::Return {
            values,
            function_value: true,
            ..
        } = program.code.get(fun.entry as usize)?
        else {
            return None;
        };
        let [body] = values.as_ref() else { return None };
        self.in_call = true;
        for arg in &call.arguments {
            self.emit(program, arg.as_ref()?, f)?;
        }
        let mut params = SmallVec::<[u32; 8]>::new();
        for param in fun.parameters.iter() {
            if !fun.local_variables.contains(&param.target.variable) {
                return None;
            }
            let slot = self.target(program, &param.target, true)?;
            if params.contains(&slot) {
                return None;
            }
            params.push(slot);
        }
        for slot in params.into_iter().rev() {
            f.instructions().local_set(slot);
        }
        self.emit(program, body, f)?;
        self.in_call = false;
        self.calls.push((self.bit, call.function));
        f.instructions()
            .local_tee(LAST)
            .local_get(CALLS)
            .i64_const(1)
            .i64_add()
            .local_set(CALLS)
            .local_get(BUDGET)
            .i64_const(1)
            .i64_sub()
            .local_set(BUDGET);
        Some(())
    }

    fn counted_loop(&mut self, program: &Program, pc: u32) -> Option<Function> {
        let Instruction::JumpIfLoopEnd(test) = program.code.get(pc as usize)? else {
            return None;
        };
        self.cost = test.target.checked_sub(pc)?;
        self.exit = test.target;
        if !(3..=MAX_LOOP).contains(&self.cost) {
            return None;
        }
        let last = test.target - 1;
        if !matches!(program.code.get(last as usize)?, Instruction::Jump { target, .. } if *target == pc)
        {
            return None;
        }
        let current = self.target(program, &test.variable, false)?;
        let end = self.target(program, &test.end, false)?;
        let step = self.target(program, &test.step, false)?;
        let mut branches = Branches::scan(program, pc + 1..last, Some(test.target))?;
        let mut f = Function::new([(ARG2, ValType::I64)]);
        for i in 0..WORDS as u32 {
            f.instructions()
                .local_get(0)
                .i64_load(address(i as usize))
                .local_set(i + 1);
        }
        f.instructions()
            .block(BlockType::Empty)
            .loop_(BlockType::Empty)
            .local_get(BUDGET)
            .local_get(COST)
            .i64_lt_u()
            .br_if(1)
            .local_get(step)
            .i64_eqz()
            .br_if(1)
            .local_get(current)
            .local_get(end)
            .i64_ge_s()
            .local_get(current)
            .local_get(end)
            .i64_le_s()
            .local_get(step)
            .i64_const(0)
            .i64_gt_s()
            .select()
            .br_if(1)
            .local_get(BUDGET)
            .i64_const(1)
            .i64_sub()
            .local_set(BUDGET);
        branches.open(&mut f);
        for index in pc + 1..=last {
            if !branches.enter(index, &mut f) && index != last {
                continue;
            }
            f.instructions()
                .local_get(BUDGET)
                .i64_const(1)
                .i64_sub()
                .local_set(BUDGET)
                .local_get(TRACE)
                .i64_const((1_u64 << (index - pc)) as i64)
                .i64_or()
                .local_set(TRACE);
            if index == last {
                continue;
            }
            self.bit = 1_u64 << (index - pc);
            match program.code.get(index as usize)? {
                Instruction::Set(x) => {
                    self.assignment(program, &x.target, &x.value, false, [end, step], &mut f)?
                }
                Instruction::Add(x) => {
                    self.assignment(program, &x.target, &x.value, true, [end, step], &mut f)?
                }
                Instruction::Update(x) if x.operation == BinaryOp::Add => {
                    self.assignment(program, &x.target, &x.value, true, [end, step], &mut f)?
                }
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    self.emit(program, condition, &mut f)?;
                    f.instructions().i64_eqz();
                    if *target == self.exit {
                        f.instructions().if_(BlockType::Empty);
                        emit_exit(&mut f, branches.targets.len() as u32 + 2);
                        f.instructions().end();
                    } else {
                        f.instructions().br_if(branches.depth(*target)?);
                    }
                }
                Instruction::Jump { target, .. } => {
                    if *target == self.exit {
                        emit_exit(&mut f, branches.targets.len() as u32 + 1);
                    } else {
                        f.instructions().br(branches.depth(*target)?);
                    }
                }
                _ => return None,
            }
        }
        f.instructions()
            .local_get(ITERATIONS)
            .i64_const(1)
            .i64_add()
            .local_set(ITERATIONS)
            .br(0)
            .end()
            .end();
        for i in 0..WORDS as u32 {
            f.instructions()
                .local_get(0)
                .local_get(i + 1)
                .i64_store(address(i as usize));
        }
        if self.characters.iter().any(|(_, owner)| match owner {
            Owner::Fixed(_) => false,
            Owner::Slot(owner) => self
                .slots
                .iter()
                .enumerate()
                .any(|(i, slot)| self.writes[i] != 0 && slot == owner),
        }) {
            return None;
        }
        Some(f)
    }

    fn assignment(
        &mut self,
        program: &Program,
        target: &VariableTarget,
        code: &ExprCode,
        add: bool,
        bounds: [u32; 2],
        f: &mut Function,
    ) -> Option<()> {
        let slot = self.target(program, target, true)?;
        if bounds.contains(&slot) {
            return None;
        }
        if add {
            f.instruction(&Op::LocalGet(slot));
        }
        self.emit(program, code, f)?;
        if add {
            f.instruction(&Op::I64Add);
        }
        f.instruction(&Op::LocalSet(slot));
        Some(())
    }
}

fn emit_exit(f: &mut Function, depth: u32) {
    f.instructions()
        .i64_const(1)
        .local_set(EXIT)
        .local_get(ITERATIONS)
        .i64_const(1)
        .i64_add()
        .local_set(ITERATIONS)
        .br(depth);
}

fn lower(program: &Program, pc: u32) -> Option<(Plan, Vec<u8>)> {
    let mut plan = Plan::default();
    let mut f = plan.counted_loop(program, pc)?;
    f.instruction(&Op::End);
    Some((plan, module(&[], &f)))
}

impl Vm {
    pub(in crate::vm) fn run_jit_loop(&mut self, pc: u32, remaining: &mut u32) -> bool {
        if self.debugger.is_some() || !self.pending_expressions.is_empty() {
            return false;
        }
        match self.jit.loops.observe(&self.program, &self.metadata, pc) {
            Ok(Observation::Ready) => {}
            Ok(Observation::Cold) => return false,
            Ok(Observation::Rejected(reason)) => {
                self.jit.reject(pc, reason);
                return false;
            }
            Err(_) => {
                self.jit.failures += 1;
                return false;
            }
        }

        let kernel = &self.jit.loops.kernels[&pc];
        let mut values = [0_i64; WORDS];
        let limit = u64::from(*remaining) + 1;
        let cost = u64::from(kernel.plan.cost) + kernel.plan.calls.len() as u64;
        if limit < cost * 3 {
            return false;
        }
        values[0] = limit as i64;
        values[COST as usize - 1] = cost as i64;
        if !kernel.plan.calls.is_empty()
            && (!self.data.reference_bindings.is_empty()
                || !self.data.reference_storage_bindings.is_empty()
                || self
                    .validate_frame_replacements(self.current_function)
                    .is_err())
        {
            return false;
        }
        for (position, (value, slot)) in values[FIRST as usize - 1..]
            .iter_mut()
            .zip(&kernel.plan.slots)
            .enumerate()
        {
            if self.is_reference_storage_bound(slot.id) {
                return false;
            }
            let character = kernel.plan.characters.iter().find(|(i, _)| *i == position);
            let n = if let Some((_, owner)) = character {
                let owner = match owner {
                    Owner::Fixed(n) => *n,
                    Owner::Slot(owner) => {
                        if self.is_reference_storage_bound(owner.id) {
                            return false;
                        }
                        let Some(n) = self.plain_integer_at(owner.id, owner.index.as_slice())
                        else {
                            return false;
                        };
                        n
                    }
                };
                let Some(index) = slot.index else {
                    return false;
                };
                self.plain_integer_at(slot.id, &[owner, index])
            } else {
                self.plain_integer_at(slot.id, slot.index.as_slice())
            };
            let Some(n) = n else {
                return false;
            };
            *value = n;
        }
        let slots = &kernel.plan.slots;
        if slots.iter().enumerate().any(|(i, slot)| {
            kernel.plan.writes[i] != 0
                && slot.index.is_some()
                && self.data.dense_variables[slot.id as usize].is_none()
        }) {
            return false;
        }
        if invoke(&kernel.run, values.as_mut_ptr()).is_err() {
            self.jit.loops.disable(pc);
            self.jit.failures += 1;
            return false;
        }
        let spent = limit - values[0] as u64;
        if spent == 0 {
            return false;
        }
        let iterations = values[1] as u64;
        let trace = values[2] as u64;
        let cost = kernel.plan.cost;
        let calls = values[CALLS as usize - 1] as u64;
        if calls > 0 {
            self.jit.inlined += calls;
            self.function_result = Value::Int(values[LAST as usize - 1]);
            for &(bit, id) in &kernel.plan.calls {
                if bit & trace != 0 {
                    self.executed_functions[id as usize] = true;
                    let pc = self.program.functions[id as usize].entry;
                    if let Some(builtin) = self.instruction_builtins[pc as usize] {
                        self.executed_builtins[usize::from(builtin.get() - 1)] = true;
                    }
                }
            }
        }
        for &(bit, builtin) in &kernel.plan.builtins {
            if bit & trace != 0 {
                self.executed_builtins[builtin as usize] = true;
            }
        }
        let writes = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| kernel.plan.writes[*i] & trace != 0)
            .map(|(i, &slot)| (slot, values[FIRST as usize - 1 + i]))
            .collect::<SmallVec<[_; MAX_SLOTS]>>();
        let kernel = self
            .jit
            .loops
            .kernels
            .get_mut(&pc)
            .expect("compiled loop exists");
        if iterations < 3 {
            kernel.short_runs += 1;
        } else {
            kernel.short_runs = 0;
        }
        if kernel.short_runs >= 16 {
            self.jit.loops.disable(pc);
            self.jit.retired += 1;
        }
        for offset in 1..cost {
            if trace & (1_u64 << offset) != 0
                && let Some(id) = self.instruction_builtins[(pc + offset) as usize]
            {
                self.record_builtin(u32::from(id.get() - 1));
            }
        }
        for (slot, value) in writes {
            self.write_jit_slot(slot, value);
        }
        self.jit.iterations += iterations;
        *remaining = (limit - spent) as u32;
        self.pc = if values[EXIT as usize - 1] == 0 {
            pc
        } else {
            pc + cost
        };
        true
    }
}
