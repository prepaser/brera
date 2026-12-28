use super::*;
use cost::Sample;
mod guard;
mod integer;
mod loops;
pub(super) mod region;
mod text;
mod trace;
use loops::CountedLoop;
use text::{Text, TextResult};

const RESULT: usize = 0;
const LAST_CALL: usize = 1;
const LIMIT: usize = 2;
const FORMATTED: usize = 3;
const FIRST: usize = 4;
const CHANGED: usize = 128;
const TRACE: usize = 2 * CHANGED;
const ROWS: usize = TRACE + MAX_STEPS;
const MAX_DEPTH: usize = 10;
const MAX_EXPR_OPS: usize = 512;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Index {
    Fixed(i64),
    Argument(usize, i64),
    Cell(Slot, i64),
}

impl Index {
    fn depends_on(self, slot: Slot) -> bool {
        matches!(self, Self::Cell(s,_) if s == slot)
    }

    fn resolve(self, vm: &Vm, args: &[Option<PreparedCallArgument>]) -> Option<i64> {
        match self {
            Self::Fixed(n) => Some(n),
            Self::Cell(slot, add) => Some(vm.fixed_integer(slot)?.wrapping_add(add)),
            Self::Argument(i, add) => Some(argument(args, i)?.wrapping_add(add)),
        }
    }
}

fn literal_default(param: &brera_core::FunctionParameter) -> Option<&ExprCode> {
    param
        .default
        .as_ref()
        .filter(|code| matches!(code.as_slice(), [ExprOp::Int(_)] | [ExprOp::String(_)]))
}

fn argument(args: &[Option<PreparedCallArgument>], i: usize) -> Option<i64> {
    match args.get(i)?.as_ref()? {
        PreparedCallArgument::Value(Value::Int(n)) => Some(*n),
        _ => None,
    }
}

#[derive(PartialEq, Eq)]
enum Input {
    Param(Slot, usize),
    Equal(Text, Text),
    Dispatch(Text, u32),
    Length(Text, bool),
    Cell(Slot),
    Indexed {
        id: VariableId,
        owner: Option<Index>,
        key: Index,
        operation: Option<(BinaryOp, Index)>,
        empty: bool,
    },
}

#[derive(Default)]
pub(super) struct CallPlan {
    sparse_writes: Vec<VariableId>,
    builtins: Vec<(usize, u32)>,
    inputs: Vec<Input>,
    guarded: Vec<(usize, guard::Guard)>,
    text_params: Vec<(usize, Slot, Text)>,
    text_results: Vec<TextResult>,
    text_temps: Vec<(usize, Slot, Text)>,
    temp_owner: Option<u32>,
    specialized: bool,
    writes: Vec<(usize, usize, Slot)>,
    pub(super) steps: u32,
    weights: Vec<u32>,
    tracked: Vec<(usize, Slot)>,
    entries: Vec<(usize, u32, Entry)>,
    pub(super) end: Option<u32>,
    pub(super) region: u64,
    pub(super) branch: Option<u32>,
    counted: Option<CountedLoop>,
}

impl CallPlan {
    // Coalescing writes can change the point at which a sparse array becomes dense.
    pub(super) fn collect_sparse_writes(&mut self, metadata: &RuntimeMetadata) {
        for slot in self
            .writes
            .iter()
            .map(|w| w.2)
            .chain(self.text_params.iter().chain(&self.text_temps).map(|w| w.1))
        {
            if metadata.promotes_sparse_writes(slot.id) && !self.sparse_writes.contains(&slot.id) {
                self.sparse_writes.push(slot.id);
            }
        }
    }

    pub(super) fn can_commit(&self, data: &VmDataState) -> bool {
        self.sparse_writes
            .iter()
            .all(|&id| data.dense_variables[id as usize].is_some())
    }

    fn prepare(
        &self,
        vm: &Vm,
        args: &[Option<PreparedCallArgument>],
        words: &mut [i64],
        mut first: usize,
    ) -> Option<()> {
        for &(index, guard) in &self.guarded {
            if !guard.active(vm, args)? {
                self.prepare_range(vm, args, words, first..index)?;
                first = index + 1;
            }
        }
        self.prepare_range(vm, args, words, first..self.inputs.len())
    }

    fn prepare_range(
        &self,
        vm: &Vm,
        args: &[Option<PreparedCallArgument>],
        words: &mut [i64],
        range: std::ops::Range<usize>,
    ) -> Option<()> {
        for (dest, input) in words[FIRST + range.start..]
            .iter_mut()
            .zip(&self.inputs[range])
        {
            *dest = match *input {
                Input::Param(_, i) => argument(args, i)?,
                Input::Dispatch(text, pc) => {
                    let Instruction::SelectDispatch(dispatch) = vm.program.code.get(pc as usize)?
                    else {
                        return None;
                    };
                    let selected = text.utf8(vm, args)?;
                    i64::from(
                        vm.string_case(dispatch, selected)
                            .unwrap_or(dispatch.fallback),
                    )
                }
                Input::Equal(left, right) => {
                    i64::from(left.utf8(vm, args)? == right.utf8(vm, args)?)
                }
                Input::Length(text, unicode) => {
                    let s = text.get(vm, args)?;
                    if unicode {
                        s.utf16_len() as i64
                    } else {
                        encoded_length(&s, vm.program.project_config.east_asian_language)
                    }
                }
                Input::Cell(slot) => vm.fixed_integer(slot)?,
                Input::Indexed {
                    id,
                    owner,
                    key,
                    operation,
                    empty,
                } => {
                    let mut index = key.resolve(vm, args)?;
                    if let Some((op, rhs)) = operation {
                        index = Vm::integer_operation(op, index, rhs.resolve(vm, args)?).ok()?;
                    }
                    let owner = match owner {
                        Some(owner) => Some(owner.resolve(vm, args)?),
                        None => None,
                    };
                    let pair = [owner.unwrap_or_default(), index];
                    let indices = &pair[usize::from(owner.is_none())..];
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
    current_step: usize,
    guard: Option<guard::Guard>,
    indices: Vec<(Slot, Index)>,
    text_reads: Vec<Slot>,
    pub(super) failed_pc: Option<u32>,
    pub(super) selected: Option<u32>,
    pub(super) selector: Option<usize>,
    pub(super) reason: &'static str,
}

fn numeric_function() -> Function {
    Function::new([(integer::FIRST_LOCAL - 1 + integer::LOCALS, ValType::I64)])
}

fn load(f: &mut Function, word: usize) {
    f.instructions().local_get(0).i64_load(address(word));
}

// A transient non-default value can materialize a lazy array even if the final value is the default.
fn store(f: &mut Function, word: usize, track: bool) {
    if track {
        f.instructions().local_tee(1);
        load(f, word);
        f.instructions()
            .i64_ne()
            .if_(BlockType::Empty)
            .local_get(0)
            .i64_const(1)
            .i64_store(address(CHANGED + word))
            .end()
            .local_get(1);
    }
    f.instructions().i64_store(address(word));
}

fn increment(f: &mut Function, word: usize) {
    f.instructions().local_get(0);
    load(f, word);
    f.instructions()
        .i64_const(1)
        .i64_add()
        .i64_store(address(word));
}

impl<'a> Builder<'a> {
    pub(super) fn new(program: &'a Program, metadata: &'a RuntimeMetadata) -> Self {
        Self {
            selected: None,
            selector: None,
            reason: "variable or operand",
            failed_pc: None,
            program,
            metadata,
            plan: CallPlan::default(),
            functions: Vec::new(),
            path: Vec::new(),
            indices: Vec::new(),
            text_reads: Vec::new(),
            ops_left: MAX_EXPR_OPS,
            current_step: 0,
            guard: None,
        }
    }

    pub(super) fn build(&mut self, id: u32) -> Option<Vec<u8>> {
        if !self.metadata.frame_global_initializers.is_empty() {
            self.reason = "frame initializer";
            return None;
        }
        let mut root = numeric_function();
        self.bind(id, None, &mut root)?;
        self.body(id, Entry::Root, &mut root)?;
        Some(self.finish(root))
    }

    pub(super) fn expression(&mut self, pc: u32) -> Option<Vec<u8>> {
        let Instruction::Return {
            values,
            function_value: true,
            ..
        } = self.program.code.get(pc as usize)?
        else {
            return None;
        };
        let [code] = values.as_ref() else { return None };
        let mut f = numeric_function();
        self.step(pc, &mut f)?;
        self.expr(code, &mut f)?;
        if !self.plan.entries.is_empty() && !self.metadata.frame_global_initializers.is_empty() {
            return None;
        }
        f.instructions().end();
        Some(self.finish(f))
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
        if !matches!(input, Input::Cell(_) | Input::Param(_, _)) {
            if let Some(i) = self.plan.inputs.iter().position(|other| *other == input) {
                // A read shared across paths must be available on either path.
                self.plan
                    .guarded
                    .retain(|&(index, guard)| index != i || Some(guard) == self.guard);
                return Some(FIRST + i);
            }
            if let Some(guard) = self.guard {
                self.plan.guarded.push((self.plan.inputs.len(), guard));
            }
        }
        let word = FIRST + self.plan.inputs.len();
        if word >= CHANGED {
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
        counter: usize,
        param: Option<usize>,
    ) -> Option<usize> {
        let slot = self.slot(target.variable, &target.indices)?;
        if owner.is_some_and(|fun| !fun.local_variables.contains(&slot.id))
            || self.program.variable_layouts[slot.id as usize].constant
            || self
                .plan
                .counted
                .as_ref()
                .is_some_and(|l| l.conflicts(slot))
            || self.plan.inputs.iter().any(|input| match input {
                Input::Indexed {
                    id,
                    owner,
                    key,
                    operation,
                    ..
                } => {
                    *id == slot.id
                        || key.depends_on(slot)
                        || owner.is_some_and(|i| i.depends_on(slot))
                        || operation.is_some_and(|(_, i)| i.depends_on(slot))
                }
                _ => false,
            })
        {
            return None;
        }
        self.indices.retain(|(s, _)| *s != slot);
        let word = if let Some(n) = param {
            if self.plan.writes.iter().any(|&(_, _, s)| s == slot) {
                return None;
            }
            self.indices.push((slot, Index::Argument(n, 0)));
            self.add_input(Input::Param(slot, n))?
        } else {
            self.cell(slot)?
        };
        self.plan.writes.push((counter, word, slot));
        Some(word)
    }

    fn index(&self, code: &[ExprOp]) -> Option<Index> {
        let (op, add) = match code {
            [ExprOp::Int(i)] => return Some(Index::Fixed(*i)),
            [op] => (op, 0),
            [op, ExprOp::Int(n), ExprOp::Binary(BinaryOp::Add)]
            | [ExprOp::Int(n), op, ExprOp::Binary(BinaryOp::Add)] => (op, *n),
            [op, ExprOp::Int(n), ExprOp::Binary(BinaryOp::Sub)] => (op, n.wrapping_neg()),
            _ => return None,
        };
        let slot = match op {
            ExprOp::Load(id) => self.slot(*id, &[])?,
            ExprOp::LoadIndexed(x) => self.slot(x.variable, &x.indices)?,
            _ => return None,
        };
        if let Some((_, key)) = self.indices.iter().find(|(s, _)| *s == slot) {
            if let Index::Cell(source, _) = key
                && self.plan.writes.iter().any(|&(_, _, s)| s == *source)
            {
                return None;
            }
            return Some(match *key {
                Index::Argument(i, n) => Index::Argument(i, n.wrapping_add(add)),
                Index::Fixed(n) => Index::Fixed(n.wrapping_add(add)),
                Index::Cell(s, n) => Index::Cell(s, n.wrapping_add(add)),
            });
        }
        (!self.plan.writes.iter().any(|&(_, _, s)| s == slot)).then_some(Index::Cell(slot, add))
    }

    fn indexed(&mut self, x: &IndexedExpr, empty: bool, f: &mut Function) -> Option<()> {
        let id = x.variable;
        let layout = self.program.variable_layouts.get(id as usize)?;
        if layout.forbidden
            || layout.reference
            || layout.computed != ComputedVariable::None
            || layout.dimensions.len() != 1
            || x.indices.len() != 1 + usize::from(layout.character)
            || !self.stable(id)
            || self.plan.writes.iter().any(|(_, _, slot)| slot.id == id)
            || (empty
                && (self.program.translations.has_name_tables()
                    || self.plan.text_params.iter().any(|(_, s, _)| s.id == id)))
        {
            return None;
        }
        let owner = if layout.character {
            Some(self.index(&x.indices[0])?)
        } else {
            None
        };
        let subscript = x.indices.last()?;
        let key = self.index(subscript);
        if let Some(counted) = &self.plan.counted {
            if id == counted.induction.id
                || owner.is_some_and(|index| index.depends_on(counted.induction))
            {
                return None;
            }
            if key.is_none() || key.is_some_and(|index| index.depends_on(counted.induction)) {
                return self.row(x, owner, key, empty, f);
            }
        }
        let (key, operation) = match (key, subscript.as_slice()) {
            (Some(index), _) => (index, None),
            (None, [left, right, ExprOp::Binary(op)]) => (
                self.index(std::slice::from_ref(left))?,
                Some((*op, self.index(std::slice::from_ref(right))?)),
            ),
            (None, [right, ExprOp::BinaryRightFirst(binary)]) => (
                self.index(&binary.left)?,
                Some((binary.operation, self.index(std::slice::from_ref(right))?)),
            ),
            _ => return None,
        };
        let input = Input::Indexed {
            id,
            owner,
            key,
            operation,
            empty,
        };
        let word = self.add_input(input)?;
        load(f, word);
        Some(())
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
            self.indexed(x, true, f)?;
            if *op == BinaryOp::NotEqual {
                f.instructions().i64_eqz().i64_extend_i32_u();
            }
            return Some(());
        }
        if (3..=integer::LOCALS as usize).contains(&code.len()) && self.integer_terms(code, f)? {
            return Some(());
        }
        for (i, op) in code.iter().enumerate() {
            match op {
                ExprOp::Load(id) => {
                    let slot = self.slot(*id, &[])?;
                    load(f, self.cell(slot)?);
                }
                ExprOp::LoadIndexed(x) => {
                    if let Some(slot) = self.slot(x.variable, &x.indices) {
                        load(f, self.cell(slot)?);
                    } else {
                        self.indexed(x, false, f)?;
                    }
                }
                ExprOp::Function(call) => self.call(call, ValueType::Integer, f)?,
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
                    self.plan.builtins.push((self.current_step, b.builtin));
                }
                ExprOp::Builtin(b) => {
                    for arg in &b.arguments {
                        self.expr(arg, f)?;
                    }
                    if builtins::emit(b.builtin, b.arguments.len(), 1, f).is_none() {
                        self.reason = "builtin";
                        return None;
                    }
                    self.plan.builtins.push((self.current_step, b.builtin));
                }
                _ => {
                    if numeric_op(op, 1, f, |arm, f, expected| {
                        let before = self.plan.builtins.len();
                        let enclosing = self.guard;
                        if enclosing.is_none()
                            && let Some(expected) = expected
                        {
                            self.guard = self.input_guard(&code[..i], expected);
                        }
                        self.expr(arm, f)?;
                        self.guard = enclosing;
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

    fn call(&mut self, call: &FunctionExpr, expected: ValueType, f: &mut Function) -> Option<()> {
        let target = self.program.function(call.function)?;
        if target.return_type != Some(expected)
            || call.arguments.len() > target.parameters.len()
            || target.parameters.len() > 8
        {
            return None;
        }
        let mut actual = SmallVec::<[_; 8]>::new();
        for (i, param) in target.parameters.iter().enumerate() {
            let code = call
                .arguments
                .get(i)
                .and_then(Option::as_ref)
                .or_else(|| literal_default(param))?;
            if self.program.variable_layouts[param.target.variable as usize].value_type
                == ValueType::String
            {
                let [op] = code.as_slice() else { return None };
                actual.push((None, Some(self.text(op)?)));
            } else {
                f.instructions().local_get(0);
                self.expr(code, f)?;
                actual.push((self.index(code), None));
            }
        }
        let caller_step = self.current_step;
        self.bind(call.function, Some(&actual), f)?;
        let inline = (2..=6).contains(&(target.end - target.entry))
            && matches!(
                self.program.code.get((target.end - 2) as usize),
                Some(Instruction::Return {
                    function_value: true,
                    ..
                })
            )
            && (target.entry..target.end - 2).all(|pc| {
                matches!(
                    self.program.code.get(pc as usize),
                    Some(Instruction::Set(_) | Instruction::Add(_) | Instruction::Update(_))
                )
            });
        if inline {
            self.body(call.function, Entry::Inline, f)?;
        } else {
            let mut callee = numeric_function();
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
        self.indices
            .retain(|(slot, _)| !target.local_variables.contains(&slot.id));
        self.current_step = caller_step;
        Some(())
    }

    fn bind(
        &mut self,
        id: u32,
        actual: Option<&[(Option<Index>, Option<Text>)]>,
        f: &mut Function,
    ) -> Option<()> {
        let root = actual.is_none();
        let fun = self.program.function(id)?;
        if fun.return_type.is_none() {
            self.reason = "return type";
            return None;
        }
        if fun.parameters.len() > 8 {
            return None;
        }
        let entry = TRACE + self.plan.weights.len();
        let mut words = SmallVec::<[usize; 8]>::new();
        for (i, param) in fun.parameters.iter().enumerate() {
            if self.program.variable_layouts[param.target.variable as usize].value_type
                == ValueType::String
            {
                let text = match actual {
                    Some(values) => values[i].1?,
                    None => Text::Param(i),
                };
                self.text_param(fun, &param.target, entry, text)?;
                continue;
            }
            let word = self.write(Some(fun), &param.target, entry, root.then_some(i))?;
            if let Some(values) = actual {
                if words.contains(&word) {
                    return None;
                }
                words.push(word);
                if let Some(index) = values[i].0 {
                    let slot = self.slot(param.target.variable, &param.target.indices)?;
                    self.indices.push((slot, index));
                }
            }
        }
        for word in words.into_iter().rev() {
            self.store_word(f, word);
        }
        Some(())
    }

    fn store_word(&mut self, f: &mut Function, word: usize) {
        let mut writes = self.plan.writes.iter().filter(|(_, w, _)| *w == word);
        let slot = writes.next().unwrap().2;
        let track = slot.index.is_some()
            && self.metadata.frame_dense_lengths[slot.id as usize].is_some()
            && (self.plan.counted.is_some() || writes.next().is_some());
        if track && !self.plan.tracked.iter().any(|&(w, _)| w == word) {
            self.plan.tracked.push((word, slot));
        }
        store(f, word, track);
    }

    fn step(&mut self, pc: u32, f: &mut Function) -> Option<usize> {
        self.step_group(pc, f, None)
    }

    fn step_group(&mut self, pc: u32, f: &mut Function, group: Option<usize>) -> Option<usize> {
        self.failed_pc = Some(pc);
        if self.plan.steps as usize >= MAX_STEPS {
            return None;
        }
        let counter = if let Some(counter) = group {
            self.plan.weights[counter - TRACE] += 1;
            counter
        } else {
            let counter = TRACE + self.plan.weights.len();
            self.plan.weights.push(1);
            counter
        };
        self.current_step = counter;
        self.plan.steps += 1;
        if let Some(builtin) = self.metadata.instruction_builtins[pc as usize] {
            self.plan
                .builtins
                .push((counter, u32::from(builtin.get() - 1)));
        }
        if group.is_some() {
            return Some(counter);
        }
        if self.plan.counted.is_some() {
            increment(f, counter);
        } else {
            f.instructions()
                .local_get(0)
                .i64_const(1)
                .i64_store(address(counter));
        }
        Some(counter)
    }

    fn assignment(
        &mut self,
        owner: Option<&brera_core::Function>,
        instruction: &Instruction,
        counter: usize,
        f: &mut Function,
        unconditional: bool,
    ) -> Option<()> {
        let (target, value, op) = match instruction {
            Instruction::Set(x) => (&x.target, &x.value, None),
            Instruction::Add(x) => (&x.target, &x.value, Some(BinaryOp::Add)),
            Instruction::Update(x) => (&x.target, &x.value, Some(x.operation)),
            _ => return None,
        };
        let slot = self.slot(target.variable, &target.indices)?;
        f.instructions().local_get(0);
        if op.is_some() {
            load(f, self.cell(slot)?);
        }
        self.expr(value, f)?;
        if let Some(op) = op {
            arithmetic(&ExprOp::Binary(op), f)?;
        }
        let index = if unconditional && op.is_none() {
            self.index(value)
        } else {
            None
        };
        let word = self.write(owner, target, counter, None)?;
        self.store_word(f, word);
        if let Some(key) = index {
            self.indices.push((slot, key));
        }
        Some(())
    }

    fn body(&mut self, id: u32, kind: Entry, f: &mut Function) -> Option<()> {
        let fun = self.program.function(id)?;
        if !fun.callable
            || fun.event
            || self.path.contains(&id)
            || self.path.len() >= MAX_DEPTH
            || fun.local_variables.iter().any(|&v| {
                let l = &self.program.variable_layouts[v as usize];
                (l.dynamic && !fun.temporary_variables.contains(&v)) || l.reference
            })
        {
            self.reason = "frame or recursion";
            return None;
        }
        self.path.push(id);
        let selected = self.selected_dispatch(fun, kind);
        if !fun.temporary_variables.is_empty() && !matches!(kind, Entry::Root) && selected.is_none()
        {
            self.reason = "nested temporaries";
            return None;
        }
        self.plan.specialized |= selected.is_some();
        let mut branches =
            Branches::scan_selected(self.program, fun.entry..fun.end, None, selected).or_else(
                || {
                    self.reason = if fun.end - fun.entry > MAX_STEPS as u32 && selected.is_none() {
                        "size"
                    } else {
                        "branch targets"
                    };
                    None
                },
            )?;
        branches.open(f);
        let mut unconditional = true;
        let mut select = None;

        let enclosing_guard = self.guard;
        let mut arms: Option<guard::Arms> = None;
        let mut trace = trace::Trace::default();
        for pc in fun.entry..fun.end {
            self.guard = enclosing_guard.or_else(|| arms.as_ref()?.at(pc));
            if branches.targets.first() == Some(&pc) {
                trace.split();
            }
            if !branches.enter(pc, f) {
                continue;
            }
            let instruction = self.program.code.get(pc as usize)?;
            let counter = trace.step(
                self,
                pc,
                f,
                matches!(
                    instruction,
                    Instruction::Set(_) | Instruction::Add(_) | Instruction::Update(_)
                ),
            )?;
            if pc == fun.entry {
                self.plan.entries.push((counter, id, kind));
            }
            match instruction {
                Instruction::SetInternal {
                    variable, value, ..
                } if fun.temporary_variables.contains(variable) => {
                    if !matches!(self.program.code.get(pc as usize+1)?,Instruction::SelectDispatch(x) if x.variable==*variable)
                    {
                        return None;
                    }
                    if self.plan.temp_owner.is_some_and(|owner| owner != id) {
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
                            self.plan.writes.push((counter, word, slot));
                            Selector::Integer(word)
                        }
                        ValueType::String => {
                            let [op] = value.as_slice() else { return None };
                            let text = self.text(op)?;
                            self.plan.text_temps.push((counter, slot, text));
                            Selector::String(text)
                        }
                    });
                }
                Instruction::SelectDispatch(x) => {
                    let selector = select.take()?;
                    if let Some((at, target)) = selected
                        && at == pc
                    {
                        f.instructions().br(branches.depth(target)?);
                        continue;
                    }
                    match selector {
                        Selector::Integer(word) => {
                            for case in &x.integers {
                                load(f, word);
                                f.instructions()
                                    .i64_const(case.value)
                                    .i64_eq()
                                    .br_if(branches.depth(case.target)?);
                            }
                        }
                        Selector::String(text) if x.strings.len() >= 12 => {
                            let word = self.add_input(Input::Dispatch(text, pc))?;
                            for case in &x.strings {
                                load(f, word);
                                f.instructions()
                                    .i64_const(i64::from(case.target))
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
                op @ (Instruction::Set(_) | Instruction::Add(_) | Instruction::Update(_)) => {
                    self.assignment(Some(fun), op, counter, f, unconditional)?;
                }
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    if unconditional && enclosing_guard.is_none() {
                        arms = self.arms(condition, pc, *target, fun.end);
                    }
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
        self.guard = enclosing_guard;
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

    pub(in crate::vm) fn compiled_call(
        &mut self,
        id: u32,
        args: &PreparedCallArguments,
    ) -> Option<Value> {
        if self.jit.fuel < 2 {
            return None;
        }
        let mut filled;
        let args = if args.iter().any(Option::is_none) {
            let fun = self.program.function(id)?;
            filled = args.clone();
            for (param, value) in fun.parameters.iter().zip(&mut filled) {
                if value.is_none() {
                    let Some(code) = literal_default(param) else {
                        #[cfg(feature = "vm-profile")]
                        {
                            self.jit.skips.defaults += 1;
                        }
                        return None;
                    };
                    *value = Some(PreparedCallArgument::Value(self.single_value(code)?));
                }
            }
            &filled
        } else {
            args
        };
        let site = if let Some(&index) = self.jit.sites.selectors.get(&id) {
            let selected = Text::Param(index).utf8(self, args)?;
            let pc = self.program.function(id)?.entry + 1;
            let Instruction::SelectDispatch(dispatch) = self.program.code.get(pc as usize)? else {
                return None;
            };
            let target = self
                .string_case(dispatch, selected)
                .unwrap_or(dispatch.fallback);
            Site::Case {
                function: id,
                target,
            }
        } else {
            Site::Call(id)
        };
        let (result, spent) = self.execute_site(site, args, self.jit.fuel)?;
        self.jit.fuel -= spent;
        Some(result)
    }

    pub(in crate::vm) fn compiled_return(&mut self) -> Option<i64> {
        let site = Site::Expression(self.pc - 1);
        let (Value::Int(value), spent) = self.execute_site(site, &[], self.jit.fuel + 1)? else {
            return None;
        };
        self.jit.fuel -= spent - 1;
        self.jit.expressions += 1;
        Some(value)
    }

    pub(in crate::vm) fn run_jit_region(
        &mut self,
        instruction: &Instruction,
        pc: u32,
        remaining: &mut u32,
    ) -> bool {
        let site = match instruction {
            Instruction::JumpIfLoopEnd(_) if self.pending_expressions.is_empty() => Site::Loop(pc),
            op if can_start_block(op) => Site::Block(pc),
            _ => return false,
        };
        let Some((_, spent)) = self.execute_site(site, &[], *remaining + 1) else {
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
        if self.jit.sites.probe.is_some()
            || self.debugger.is_some()
            || !self.data.reference_storage_bindings.is_empty()
            || !self.data.reference_bindings.is_empty()
            || !self.jit.available(&self.program, &self.metadata, site)
        {
            return None;
        }
        let mut words = std::mem::take(&mut self.jit.scratch);
        let outcome = self.invoke_site(site, args, budget, &mut words);
        self.jit.scratch = words;
        outcome
    }

    fn invoke_site(
        &mut self,
        site: Site,
        args: &[Option<PreparedCallArgument>],
        budget: u32,
        words: &mut Vec<i64>,
    ) -> Option<(Value, u32)> {
        #[cfg(feature = "vm-profile")]
        let started = now();
        if words.len() < ROWS {
            words.resize(ROWS, 0);
        }
        // A completed batch revisits the header just to exit. Never sample that visit.
        let (first, iterations) = if matches!(site, Site::Loop(_)) {
            let plan = &self.jit.sites.ready[&site].plan;
            let counted = plan.counted.as_ref()?;
            plan.prepare_range(self, args, words, 0..counted.header)?;
            (counted.header, counted.iterations(words)?)
        } else {
            (0, 0)
        };
        let sample = self
            .jit
            .sites
            .sample(site, self.call_stack.len(), budget, &self.data);
        if matches!(sample, Sample::Interpreter) {
            return None;
        }
        let compiled = &self.jit.sites.ready[&site];
        let plan = &compiled.plan;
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
        words[RESULT] = 0;
        for &(word, _) in &plan.tracked {
            words[CHANGED + word] = 0;
        }
        let end = TRACE + plan.weights.len();
        words[TRACE..end].fill(0);
        if plan.prepare(self, args, words, first).is_none() {
            if self.jit.sites.miss(site) {
                self.jit.retired += 1;
            }
            return None;
        }
        if let Some(counted) = &plan.counted {
            let mut limit = iterations.min(u64::from(budget / plan.steps)) as usize;
            if matches!(sample, Sample::Timed(_)) {
                limit = limit.min(loops::WINDOW);
            }
            let prepared = counted.prepare(self, words, limit);
            #[cfg(feature = "vm-profile")]
            if prepared.is_none() {
                self.jit.skips.rows += 1;
            }
            prepared?;
        }
        #[cfg(feature = "vm-profile")]
        let prepared = now();
        if invoke(&compiled.run, words.as_mut_ptr()).is_err() {
            self.jit.failures += 1;
            self.jit.sites.remove(site);
            return None;
        }
        #[cfg(feature = "vm-profile")]
        let ran = now();
        if plan.tracked.iter().any(|&(word, s)| {
            words[CHANGED + word] != 0
                && self.data.dense_variables[s.id as usize].is_none()
                && self.plain_integer_at(s.id, s.index.as_slice()) == Some(words[word])
        }) {
            return None;
        }
        let result = plan.result(self, args, words)?;
        let spent = words[TRACE..end]
            .iter()
            .zip(&plan.weights)
            .map(|(&n, &weight)| n as u32 * weight)
            .sum::<u32>();
        let mut texts = SmallVec::<[_; 4]>::new();
        for &(counter, slot, text) in plan.text_params.iter().chain(&plan.text_temps) {
            if words[counter] != 0 {
                texts.push((slot, text.get(self, args)?.into_owned()));
            }
        }
        let mut charged = spent;
        if let Some(end) = plan.end {
            self.pc = if plan.region != 0 {
                words[RESULT] as u32
            } else if words[RESULT] == 0 {
                plan.branch.unwrap_or(end)
            } else {
                end
            };
            if let Some(counted) = &plan.counted {
                // Charge the final header test only when this slice can execute it.
                if self.pc == end && spent < budget && counted.finished(words) {
                    self.pc = counted.exit;
                    charged += 1;
                }
                counted.committed(words);
                self.jit.iterations += words[TRACE] as u64;
            } else {
                self.jit.blocks += 1;
            }
            if plan
                .entries
                .iter()
                .any(|&(counter, _, _)| words[counter] != 0)
            {
                self.function_result = Value::Int(words[LAST_CALL]);
            }
        }
        if plan.specialized {
            self.jit.specialized += 1;
        }
        for &(counter, function, kind) in &plan.entries {
            if words[counter] != 0 {
                self.executed_functions[function as usize] = true;
                match kind {
                    Entry::Root => self.jit.calls += 1,
                    Entry::Direct => self.jit.direct += words[counter] as u64,
                    Entry::Inline => self.jit.inlined += words[counter] as u64,
                }
            }
        }
        for &(counter, builtin) in &plan.builtins {
            if words[counter] != 0 {
                self.executed_builtins[builtin as usize] = true;
            }
        }
        let mut stores = SmallVec::<[_; 8]>::new();
        let mut stored = 0u128;
        for &(counter, word, slot) in &plan.writes {
            if words[counter] != 0 && stored & (1u128 << word) == 0 {
                stored |= 1u128 << word;
                stores.push((slot, words[word]));
            }
        }
        for (slot, value) in texts {
            self.set_internal_resolved(slot.id, slot.index.as_slice().to_vec(), Value::Text(value));
        }
        for (slot, value) in stores {
            self.write_integer_slot(slot, value);
        }
        #[cfg(feature = "vm-profile")]
        self.jit
            .timings
            .entry(site)
            .or_default()
            .record(started, prepared, ran, spent);
        // Probe boundaries end before the header test, unless the body branched out.
        let (iterations, exited) = match site {
            Site::Loop(_) => (words[TRACE] as u32, words[RESULT] == 0),
            _ => (0, false),
        };
        self.jit
            .sites
            .completed(site, sample, spent, iterations, exited);
        Some((result, charged))
    }
}
