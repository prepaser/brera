use super::*;
use sites::Sample;
mod text;
use text::Text;

// Only these fixed offsets from the caller-provided pointer can address VM memory.
const RESULT: usize = 0;
const TRACE: usize = 1;
const LAST_CALL: usize = 2;
const FIRST: usize = 3;
const WORDS: usize = 48;
const MAX_STEPS: usize = 64;
const MAX_DEPTH: usize = 6;

#[derive(Clone, Copy)]
enum Selector {
    Integer(usize),
    String(Text),
}

#[derive(Clone, Copy)]
enum Entry {
    Root,
    Direct,
    Inline,
}

#[derive(Clone, Copy)]
enum Index {
    Fixed(i64),
    Argument(usize, i64),
    Cell(Slot, i64),
}

impl Index {
    fn resolve(self, vm: &Vm, args: &[Option<PreparedCallArgument>]) -> Option<i64> {
        match self {
            Self::Fixed(n) => Some(n),
            Self::Cell(slot, add) => Some(
                vm.plain_integer_at(slot.id, slot.index.as_slice())?
                    .wrapping_add(add),
            ),
            Self::Argument(i, add) => Some(argument(args, i)?.wrapping_add(add)),
        }
    }
}

fn argument(args: &[Option<PreparedCallArgument>], i: usize) -> Option<i64> {
    match args.get(i)?.as_ref()? {
        PreparedCallArgument::Value(Value::Int(n)) => Some(*n),
        _ => None,
    }
}

enum Input {
    Param(Slot, usize),
    Equal(Text, Text),
    Length(Text, bool),
    Cell(Slot),
    Indexed {
        id: VariableId,
        first: Index,
        second: Option<Index>,
        empty: bool,
    },
}

#[derive(Default)]
pub(super) struct CallPlan {
    pub(super) arity: usize,
    builtins: Vec<(u64, u32)>,
    inputs: Vec<Input>,
    text_params: Vec<(Slot, usize)>,
    text_results: Vec<Vec<Text>>,
    text_temps: Vec<(u64, Slot, Text)>,
    temp_owner: Option<u32>,
    writes: Vec<(u64, usize, Slot)>,
    pub(super) steps: u32,
    entries: Vec<(u64, u32, Entry)>,
    pub(super) end: Option<u32>,
    branch: Option<u32>,
}

impl CallPlan {
    fn prepare(
        &self,
        vm: &Vm,
        args: &[Option<PreparedCallArgument>],
        words: &mut [i64],
    ) -> Option<()> {
        for &(_, i) in &self.text_params {
            Text::Param(i).get(vm, args)?;
        }
        for (dest, input) in words[FIRST..].iter_mut().zip(&self.inputs) {
            *dest = match *input {
                Input::Param(_, i) => argument(args, i)?,
                Input::Equal(left, right) => {
                    i64::from(left.get(vm, args)?.as_str()? == right.get(vm, args)?.as_str()?)
                }
                Input::Length(text, unicode) => {
                    let s = text.get(vm, args)?;
                    if unicode {
                        s.utf16_len() as i64
                    } else {
                        encoded_length(&s, vm.program.project_config.east_asian_language)
                    }
                }
                Input::Cell(slot) => vm.plain_integer_at(slot.id, slot.index.as_slice())?,
                Input::Indexed {
                    id,
                    first,
                    second,
                    empty,
                } => {
                    let indices = [
                        first.resolve(vm, args)?,
                        match second {
                            Some(i) => i.resolve(vm, args)?,
                            None => 0,
                        },
                    ];
                    let indices = &indices[..1 + usize::from(second.is_some())];
                    match vm.plain_value_at(id, indices)? {
                        Value::Int(i) if !empty => *i,
                        Value::Text(s) if empty => i64::from(s.as_str()?.is_empty()),
                        _ => return None,
                    }
                }
            }
        }
        Some(())
    }
}

pub(super) struct Builder<'a> {
    program: &'a Program,
    metadata: &'a RuntimeMetadata,
    pub(super) plan: CallPlan,
    functions: Vec<Function>,
    path: Vec<u32>,
    ops_left: usize,
    current_bit: u64,
    indices: Vec<(Slot, Index)>,
    pub(super) reason: &'static str,
}

fn load(f: &mut Function, word: usize) {
    f.instructions().local_get(0).i64_load(address(word));
}

fn mark(f: &mut Function, bit: u64) {
    f.instructions().local_get(0);
    load(f, TRACE);
    f.instructions()
        .i64_const(bit as i64)
        .i64_or()
        .i64_store(address(TRACE));
}

impl<'a> Builder<'a> {
    pub(super) fn new(program: &'a Program, metadata: &'a RuntimeMetadata) -> Self {
        Self {
            reason: "variable or operand",
            program,
            metadata,
            plan: CallPlan::default(),
            functions: Vec::new(),
            path: Vec::new(),
            indices: Vec::new(),
            ops_left: 128,
            current_bit: 0,
        }
    }

    pub(super) fn build(&mut self, id: u32) -> Option<Vec<u8>> {
        if !self.metadata.frame_global_initializers.is_empty() {
            self.reason = "frame initializer";
            return None;
        }
        let mut root = Function::new([(3, ValType::I64)]);
        self.bind(id, true, &mut root)?;
        self.body(id, Entry::Root, &mut root)?;
        Some(self.finish(root))
    }

    fn finish(&mut self, root: Function) -> Vec<u8> {
        let index = self.functions.len() as u32;
        self.functions.push(root);
        let mut wrapper = Function::new([]);
        wrapper
            .instructions()
            .local_get(0)
            .local_get(0)
            .call(index)
            .i64_store(address(RESULT))
            .end();
        module(&self.functions, &wrapper)
    }

    fn stable(&self, id: VariableId) -> bool {
        !self.metadata.frame_global_variables.contains(&id)
            && !self.metadata.temporary_variables.contains(&id)
            && !self.program.variable_layouts[id as usize].dynamic
    }

    fn slot(&self, id: VariableId, indices: &[ExprCode]) -> Option<Slot> {
        if !self.stable(id) {
            return None;
        }
        Slot::fixed(self.program, id, indices, false)
    }

    fn add_input(&mut self, input: Input) -> Option<usize> {
        let word = FIRST + self.plan.inputs.len();
        if word >= WORDS {
            return None;
        }
        self.plan.inputs.push(input);
        Some(word)
    }

    fn cell(&mut self, slot: Slot) -> Option<usize> {
        if let Some(i) = self
            .plan
            .inputs
            .iter()
            .position(|input| matches!(input,Input::Cell(s)|Input::Param(s,_) if *s==slot))
        {
            return Some(FIRST + i);
        }
        self.add_input(Input::Cell(slot))
    }

    fn write(
        &mut self,
        owner: Option<&brera_core::Function>,
        target: &VariableTarget,
        bit: u64,
        param: Option<usize>,
    ) -> Option<usize> {
        let slot = self.slot(target.variable, &target.indices)?;
        if owner.is_some_and(|fun| !fun.local_variables.contains(&slot.id))
            || self.program.variable_layouts[slot.id as usize].constant
            || self.plan.writes.iter().any(|&(_, _, old)| old == slot)
            || self
                .plan
                .inputs
                .iter()
                .any(|input| matches!(input, Input::Indexed{id,..} if *id==slot.id))
        {
            return None;
        }
        let word = if let Some(n) = param {
            self.indices.push((slot, Index::Argument(n, 0)));
            self.add_input(Input::Param(slot, n))?
        } else {
            self.cell(slot)?
        };
        self.plan.writes.push((bit, word, slot));
        Some(word)
    }

    fn index(&self, code: &ExprCode) -> Option<Index> {
        let (op, add) = match code.as_slice() {
            [ExprOp::Int(i)] => return Some(Index::Fixed(*i)),
            [op] => (op, 0),
            [op, ExprOp::Int(n), ExprOp::Binary(BinaryOp::Add)] => (op, *n),
            _ => return None,
        };
        let slot = match op {
            ExprOp::Load(id) => self.slot(*id, &[])?,
            ExprOp::LoadIndexed(x) => self.slot(x.variable, &x.indices)?,
            _ => return None,
        };
        if let Some((_, key)) = self.indices.iter().find(|(s, _)| *s == slot) {
            return Some(match *key {
                Index::Argument(i, n) => Index::Argument(i, n.wrapping_add(add)),
                Index::Fixed(n) => Index::Fixed(n.wrapping_add(add)),
                Index::Cell(s, n) => Index::Cell(s, n.wrapping_add(add)),
            });
        }
        (!self.plan.writes.iter().any(|&(_, _, s)| s == slot)).then_some(Index::Cell(slot, add))
    }

    fn indexed(&mut self, x: &IndexedExpr, empty: bool) -> Option<usize> {
        let id = x.variable;
        let layout = self.program.variable_layouts.get(id as usize)?;
        if layout.forbidden
            || layout.reference
            || layout.computed != ComputedVariable::None
            || layout.dimensions.len() != 1
            || x.indices.len() != 1 + usize::from(layout.character)
            || !self.stable(id)
            || self.plan.writes.iter().any(|(_, _, slot)| slot.id == id)
            || (empty && self.program.translations.has_name_tables())
        {
            return None;
        }
        let first = self.index(&x.indices[0])?;
        let second = if layout.character {
            Some(self.index(&x.indices[1])?)
        } else {
            None
        };
        self.add_input(Input::Indexed {
            id,
            first,
            second,
            empty,
        })
    }

    fn expr(&mut self, code: &ExprCode, f: &mut Function) -> Option<()> {
        self.ops_left = self.ops_left.checked_sub(code.len())?;
        if let [
            left,
            right,
            ExprOp::Binary(op @ (BinaryOp::Equal | BinaryOp::NotEqual)),
        ] = code.as_slice()
            && let Some(a) = self.text(left)
            && let Some(b) = self.text(right)
        {
            load(f, self.add_input(Input::Equal(a, b))?);
            if *op == BinaryOp::NotEqual {
                f.instructions().i64_eqz().i64_extend_i32_u();
            }
            return Some(());
        }
        if let [
            ExprOp::LoadIndexed(x),
            ExprOp::String(id),
            ExprOp::Binary(op @ (BinaryOp::Equal | BinaryOp::NotEqual)),
        ] = code.as_slice()
            && self.program.strings.get(*id as usize)?.is_empty()
        {
            load(f, self.indexed(x, true)?);
            if *op == BinaryOp::NotEqual {
                f.instructions().i64_eqz().i64_extend_i32_u();
            }
            return Some(());
        }
        for op in code {
            match op {
                ExprOp::Load(id) => {
                    let slot = self.slot(*id, &[])?;
                    load(f, self.cell(slot)?);
                }
                ExprOp::LoadIndexed(x) => {
                    let word = if let Some(slot) = self.slot(x.variable, &x.indices) {
                        self.cell(slot)?
                    } else {
                        self.indexed(x, false)?
                    };
                    load(f, word);
                }
                ExprOp::Function(call) => self.call(call, f)?,
                ExprOp::Builtin(b)
                    if matches!(b.builtin, builtin_id::STRLENS | builtin_id::STRLENSU)
                        && self.program.translations.is_empty() =>
                {
                    let [arg] = b.arguments.as_slice() else {
                        return None;
                    };
                    let [op] = arg.as_slice() else { return None };
                    let text = self.text(op)?;
                    load(
                        f,
                        self.add_input(Input::Length(text, b.builtin == builtin_id::STRLENSU))?,
                    );
                    self.plan.builtins.push((self.current_bit, b.builtin));
                }
                ExprOp::Builtin(b) => {
                    for arg in &b.arguments {
                        self.expr(arg, f)?;
                    }
                    if builtins::emit(b.builtin, b.arguments.len(), 1, f).is_none() {
                        self.reason = "builtin";
                        return None;
                    }
                    self.plan.builtins.push((self.current_bit, b.builtin));
                }
                _ => {
                    if numeric_op(op, 1, f, |arm, f| {
                        let before = self.plan.builtins.len();
                        self.expr(arm, f)?;
                        (self.plan.builtins.len() == before).then_some(())
                    })
                    .is_none()
                    {
                        self.reason = "expression";
                        return None;
                    }
                }
            }
        }
        Some(())
    }

    fn call(&mut self, call: &FunctionExpr, f: &mut Function) -> Option<()> {
        let target = self.program.function(call.function)?;
        if call.arguments.len() != target.parameters.len() || call.arguments.len() > 8 {
            return None;
        }
        for arg in &call.arguments {
            f.instructions().local_get(0);
            self.expr(arg.as_ref()?, f)?;
        }
        let aliases = self.indices.len();
        let actual = call
            .arguments
            .iter()
            .map(|arg| arg.as_ref().and_then(|code| self.index(code)))
            .collect::<SmallVec<[_; 8]>>();
        for (param, arg) in target.parameters.iter().zip(actual) {
            if let Some(index) = arg {
                let slot = self.slot(param.target.variable, &param.target.indices)?;
                self.indices.push((slot, index));
            }
        }
        let caller_bit = self.current_bit;
        self.bind(call.function, false, f)?;
        let inline = target.end == target.entry + 2
            && matches!(
                self.program.code.get(target.entry as usize)?,
                Instruction::Return {
                    function_value: true,
                    ..
                }
            );
        if inline {
            self.body(call.function, Entry::Inline, f)?;
        } else {
            let mut callee = Function::new([(3, ValType::I64)]);
            self.body(call.function, Entry::Direct, &mut callee)?;
            let index = self.functions.len() as u32;
            self.functions.push(callee);
            f.instructions().local_get(0).call(index);
        }
        if self.path.is_empty() {
            f.instructions()
                .local_set(1)
                .local_get(0)
                .local_get(1)
                .i64_store(address(LAST_CALL))
                .local_get(1);
        }
        self.indices.truncate(aliases);
        self.current_bit = caller_bit;
        Some(())
    }

    fn bind(&mut self, id: u32, root: bool, f: &mut Function) -> Option<()> {
        let fun = self.program.function(id)?;
        if fun.return_type != Some(ValueType::Integer)
            && !(root && fun.return_type == Some(ValueType::String))
        {
            self.reason = "return type";
            return None;
        }
        if fun.end.checked_sub(fun.entry)? as usize > MAX_STEPS {
            self.reason = "size";
            return None;
        }
        if fun.parameters.len() > 8 {
            return None;
        }
        let entry = 1u64.checked_shl(self.plan.steps)?;
        let mut words = SmallVec::<[usize; 8]>::new();
        if root {
            self.plan.arity = fun.parameters.len();
        }
        for (i, param) in fun.parameters.iter().enumerate() {
            if self.program.variable_layouts[param.target.variable as usize].value_type
                == ValueType::String
            {
                if !root {
                    self.reason = "nested text argument";
                    return None;
                }
                self.text_param(fun, &param.target, i)?;
                continue;
            }
            let word = self.write(Some(fun), &param.target, entry, root.then_some(i))?;
            if !root {
                words.push(word);
            }
        }
        for word in words.into_iter().rev() {
            f.instructions().i64_store(address(word));
        }
        Some(())
    }

    fn step(&mut self, pc: u32, f: &mut Function) -> Option<u64> {
        let bit = 1u64.checked_shl(self.plan.steps)?;
        self.current_bit = bit;
        self.plan.steps += 1;
        if let Some(builtin) = self.metadata.instruction_builtins[pc as usize] {
            self.plan.builtins.push((bit, u32::from(builtin.get() - 1)));
        }
        mark(f, bit);
        Some(bit)
    }

    pub(super) fn block(&mut self, start: u32, end: u32) -> Option<Vec<u8>> {
        let mut f = Function::new([(3, ValType::I64)]);
        let mut next = start;
        while next < end {
            if self.metadata.for_header_steps.contains_key(&next) {
                break;
            }
            let Some(instruction) = self.program.code.get(next as usize) else {
                break;
            };
            let (target, value, op) = match instruction {
                Instruction::Set(x) => (&x.target, &x.value, None),
                Instruction::Add(x) => (&x.target, &x.value, Some(BinaryOp::Add)),
                Instruction::Update(x) => (&x.target, &x.value, Some(x.operation)),
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    self.step(next, &mut f)?;
                    self.expr(condition, &mut f)?;
                    self.plan.branch = Some(*target);
                    next += 1;
                    break;
                }
                _ => break,
            };
            let bit = self.step(next, &mut f)?;
            let slot = self.slot(target.variable, &target.indices)?;
            f.instructions().local_get(0);
            if op.is_some() {
                load(&mut f, self.cell(slot)?);
            }
            self.expr(value, &mut f)?;
            if let Some(op) = op {
                arithmetic(&ExprOp::Binary(op), &mut f)?;
            }
            let word = self.write(None, target, bit, None)?;
            f.instructions().i64_store(address(word));
            next += 1;
            self.plan.end = Some(next);
        }
        if next == start || (self.plan.entries.is_empty() && next - start < 5) {
            self.reason = "short block";
            return None;
        }
        if !self.plan.entries.is_empty() && !self.metadata.frame_global_initializers.is_empty() {
            return None;
        }
        if self.plan.branch.is_none() {
            f.instructions().i64_const(1);
        }
        f.instructions().end();
        self.plan.end = Some(next);
        Some(self.finish(f))
    }

    fn body(&mut self, id: u32, kind: Entry, f: &mut Function) -> Option<()> {
        let fun = self.program.function(id)?;
        if !fun.callable
            || fun.event
            || self.path.contains(&id)
            || self.path.len() >= MAX_DEPTH
            || (!fun.temporary_variables.is_empty() && !matches!(kind, Entry::Root))
            || fun.local_variables.iter().any(|&v| {
                let l = &self.program.variable_layouts[v as usize];
                (l.dynamic && !fun.temporary_variables.contains(&v)) || l.reference
            })
        {
            self.reason = "frame or recursion";
            return None;
        }
        self.path.push(id);
        let mut branches =
            Branches::scan(self.program, fun.entry..fun.end, None).or_else(|| {
                self.reason = "branch targets";
                None
            })?;
        branches.open(f);
        let mut unconditional = true;
        let mut select = None;

        for pc in fun.entry..fun.end {
            if !branches.enter(pc, f) {
                continue;
            }
            let bit = self.step(pc, f)?;
            if pc == fun.entry {
                self.plan.entries.push((bit, id, kind));
            }
            match self.program.code.get(pc as usize)? {
                Instruction::SetInternal {
                    variable, value, ..
                } if fun.temporary_variables.contains(variable) => {
                    if !matches!(self.program.code.get(pc as usize+1)?,Instruction::SelectDispatch(x) if x.variable==*variable)
                    {
                        return None;
                    }
                    self.plan.temp_owner = Some(id);
                    let kind = self.program.variable_layouts[*variable as usize].value_type;
                    let slot = Slot::typed(self.program, *variable, &[], true, kind)?;
                    select = Some(match kind {
                        ValueType::Integer => {
                            let word = self.cell(slot)?;
                            f.instructions().local_get(0);
                            self.expr(value, f)?;
                            f.instructions().i64_store(address(word));
                            self.plan.writes.push((bit, word, slot));
                            Selector::Integer(word)
                        }
                        ValueType::String => {
                            let [op] = value.as_slice() else { return None };
                            let text = self.text(op)?;
                            self.plan.text_temps.push((bit, slot, text));
                            Selector::String(text)
                        }
                    });
                }
                Instruction::SelectDispatch(x) => {
                    match select.take()? {
                        Selector::Integer(word) => {
                            for case in &x.integers {
                                load(f, word);
                                f.instructions()
                                    .i64_const(case.value)
                                    .i64_eq()
                                    .br_if(branches.depth(case.target)?);
                            }
                        }
                        Selector::String(text) => {
                            for case in &x.strings {
                                let word =
                                    self.add_input(Input::Equal(text, Text::Literal(case.value)))?;
                                load(f, word);
                                f.instructions()
                                    .i32_wrap_i64()
                                    .br_if(branches.depth(case.target)?);
                            }
                        }
                    }
                    f.instructions().br(branches.depth(x.fallback)?);
                    unconditional = false;
                }
                Instruction::ValidateCase { .. } => {}
                Instruction::Set(x) => {
                    let slot = self.slot(x.target.variable, &x.target.indices)?;
                    f.instructions().local_get(0);
                    self.expr(&x.value, f)?;
                    let word = self.write(Some(fun), &x.target, bit, None)?;
                    f.instructions().i64_store(address(word));
                    if unconditional && let Some(index) = self.index(&x.value) {
                        self.indices.push((slot, index));
                    }
                }
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    self.expr(condition, f)?;
                    f.instructions().i64_eqz().br_if(branches.depth(*target)?);
                    unconditional = false;
                }
                Instruction::Jump { target, .. } => {
                    f.instructions().br(branches.depth(*target)?);
                    unconditional = false;
                }
                Instruction::Return {
                    values,
                    function_value: true,
                    ..
                } => {
                    match values.as_ref() {
                        [] if fun.return_type == Some(ValueType::String) => {
                            self.return_text(&[], f)?
                        }
                        [code] if fun.return_type == Some(ValueType::String) => {
                            self.return_text(code, f)?
                        }

                        [] => {
                            f.instructions().i64_const(0);
                        }
                        [code] => self.expr(code, f)?,
                        _ => return None,
                    }
                    if matches!(kind, Entry::Inline) {
                        break;
                    }
                    f.instructions().return_();
                    unconditional = false;
                }
                _ => {
                    self.reason = "instruction";
                    return None;
                }
            }
        }
        if !matches!(kind, Entry::Inline) {
            f.instructions().unreachable().end();
        }
        self.path.pop();
        Some(())
    }
}

impl Vm {
    pub(in crate::vm) fn drive_compiled_calls(
        &mut self,
        machine: &mut ExpressionMachine,
        span: Span,
    ) -> Result<ExpressionProgress, VmEvent> {
        loop {
            let progress = self.drive_expression(machine, span)?;
            let ExpressionProgress::Call {
                function,
                ref values,
            } = progress
            else {
                return Ok(progress);
            };
            let Some(result) = self.compiled_call(function, values) else {
                return Ok(progress);
            };
            self.function_result = result.clone();
            machine
                .push_value(result)
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
    }

    fn compiled_call(&mut self, id: u32, args: &PreparedCallArguments) -> Option<Value> {
        if self.jit.fuel < 2 {
            return None;
        }
        let (result, spent) = self.execute_site(Site::Call(id), args, self.jit.fuel)?;
        self.jit.fuel -= spent;
        Some(result)
    }

    pub(in crate::vm) fn run_jit_block(&mut self, pc: u32, remaining: &mut u32) -> bool {
        let Some((_, spent)) = self.execute_site(Site::Block(pc), &[], *remaining + 1) else {
            return false;
        };
        *remaining -= spent - 1;
        true
    }

    fn execute_site(
        &mut self,
        site: Site,
        args: &[Option<PreparedCallArgument>],
        budget: u32,
    ) -> Option<(Value, u32)> {
        if self.debugger.is_some()
            || !self.data.reference_storage_bindings.is_empty()
            || !self.data.reference_bindings.is_empty()
            || !self.jit.available(&self.program, &self.metadata, site)
        {
            return None;
        }
        let sample = if matches!(site, Site::Call(_)) {
            self.jit
                .functions
                .sample(site, self.call_stack.len(), args.len(), budget)
        } else {
            Sample::Untimed
        };
        if matches!(sample, Sample::Interpreter) {
            return None;
        }
        let compiled = &self.jit.functions.ready[&site];
        let plan = &compiled.plan;
        if plan.steps >= budget {
            return None;
        }
        if !plan.entries.is_empty() {
            self.validate_frame_replacements(self.current_function)
                .ok()?;
        }
        if let Some(id) = plan.temp_owner
            && (self.current_function == Some(id)
                || self
                    .call_stack
                    .iter()
                    .any(|frame| frame.function == Some(id)))
        {
            return None;
        }
        let mut words = [0_i64; WORDS];
        if plan.prepare(self, args, &mut words).is_none() {
            if self.jit.functions.miss(site) {
                self.jit.retired += 1;
            }
            return None;
        }
        if invoke(&compiled.run, words.as_mut_ptr()).is_err() {
            self.jit.failures += 1;
            self.jit.functions.remove(site);
            return None;
        }
        let result = plan.result(self, args, words[RESULT])?;
        let mask = words[TRACE] as u64;
        let mut temps = SmallVec::<[_; 1]>::new();
        for &(bit, slot, text) in &plan.text_temps {
            if mask & bit != 0 {
                temps.push((slot, text.get(self, args)?.into_owned()));
            }
        }
        if let Some(end) = plan.end {
            self.pc = if words[RESULT] == 0 {
                plan.branch.unwrap_or(end)
            } else {
                end
            };
            self.jit.blocks += 1;
            if plan.entries.iter().any(|&(bit, _, _)| mask & bit != 0) {
                self.function_result = Value::Int(words[LAST_CALL]);
            }
        }
        for &(bit, function, kind) in &plan.entries {
            if mask & bit != 0 {
                self.executed_functions[function as usize] = true;
                match kind {
                    Entry::Root => self.jit.calls += 1,
                    Entry::Direct => self.jit.direct += 1,
                    Entry::Inline => self.jit.inlined += 1,
                }
            }
        }
        for &(bit, builtin) in &plan.builtins {
            if mask & bit != 0 {
                self.executed_builtins[builtin as usize] = true;
            }
        }
        let mut stores = SmallVec::<[_; 8]>::new();
        for &(bit, word, slot) in &plan.writes {
            if mask & bit != 0 {
                stores.push((slot, words[word]));
            }
        }
        let texts = plan
            .text_params
            .iter()
            .copied()
            .collect::<SmallVec<[_; 4]>>();
        for (slot, i) in texts {
            let Some(PreparedCallArgument::Value(value)) = &args[i] else {
                unreachable!()
            };
            self.set_internal_resolved(slot.id, slot.index.as_slice().to_vec(), value.clone());
        }
        for (slot, value) in temps {
            self.set_internal_resolved(slot.id, Vec::new(), Value::Text(value));
        }
        for (slot, value) in stores {
            self.write_jit_slot(slot, value);
        }
        if let Sample::Timed(start) = sample {
            self.jit.functions.timed(site, start);
        }
        Some((result, mask.count_ones()))
    }
}
