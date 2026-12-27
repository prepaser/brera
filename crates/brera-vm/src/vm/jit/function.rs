use super::*;
use wasm_encoder::{EntityType, ImportSection, MemArg, MemoryType};

// Words 0 and 1 hold the result and the executed PC mask. Other words are integer slots.
const RESULT: usize = 0;
const TRACE: usize = 1;
const FIRST: usize = 2;
const WORDS: usize = 48;
const MAX_STEPS: usize = 64;
const MAX_DEPTH: usize = 6;

#[derive(Default)]
pub(super) struct Functions {
    heat: Vec<u8>,
    ready: HashMap<u32, Compiled>,
}

impl Functions {
    pub(super) fn len(&self) -> usize {
        self.ready.len()
    }
    fn observe(
        &mut self,
        program: &Program,
        metadata: &RuntimeMetadata,
        id: u32,
    ) -> Result<bool, JsValue> {
        if self.heat.is_empty() {
            self.heat.resize(program.functions.len(), 0);
        }
        let hits = &mut self.heat[id as usize];
        if *hits == DISABLED {
            return Ok(false);
        }
        if *hits < HOT {
            *hits += 1;
            if *hits < HOT {
                return Ok(false);
            }
            *hits = DISABLED;
            if self.ready.len() >= MAX_KERNELS {
                return Ok(false);
            }
            let Some((plan, bytes)) = Builder::build(program, metadata, id) else {
                return Ok(false);
            };
            let run = compile(&bytes)?;
            self.ready.insert(id, Compiled { plan, run });
            *hits = HOT;
        }
        Ok(true)
    }
}

struct Compiled {
    plan: CallPlan,
    run: JsValue,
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
}

impl Index {
    fn resolve(self, args: &PreparedCallArguments) -> Option<i64> {
        match self {
            Self::Fixed(n) => Some(n),
            Self::Argument(i, add) => Some(argument(args, i)?.wrapping_add(add)),
        }
    }
}

fn argument(args: &PreparedCallArguments, i: usize) -> Option<i64> {
    match args.get(i)?.as_ref()? {
        PreparedCallArgument::Value(Value::Int(n)) => Some(*n),
        _ => None,
    }
}

enum Input {
    Param(Slot, usize),
    Cell(Slot),
    Indexed {
        id: VariableId,
        first: Index,
        second: Option<Index>,
        empty: bool,
    },
}

#[derive(Default)]
struct CallPlan {
    arity: usize,
    builtins: Vec<(u64, u32)>,
    inputs: Vec<Input>,
    writes: Vec<(u64, usize, Slot)>,
    steps: u32,
    entries: Vec<(u64, u32, Entry)>,
}

impl CallPlan {
    fn prepare(&self, vm: &Vm, args: &PreparedCallArguments, words: &mut [i64]) -> Option<()> {
        for (dest, input) in words[FIRST..].iter_mut().zip(&self.inputs) {
            *dest = match *input {
                Input::Param(_, i) => argument(args, i)?,
                Input::Cell(slot) => vm.plain_integer_at(slot.id, slot.index.as_slice())?,
                Input::Indexed {
                    id,
                    first,
                    second,
                    empty,
                } => {
                    let indices = [
                        first.resolve(args)?,
                        match second {
                            Some(i) => i.resolve(args)?,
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

struct Builder<'a> {
    program: &'a Program,
    metadata: &'a RuntimeMetadata,
    plan: CallPlan,
    functions: Vec<Function>,
    path: Vec<u32>,
    ops_left: usize,
    current_bit: u64,
    indices: Vec<(Slot, Index)>,
}

fn address(word: usize) -> MemArg {
    MemArg {
        offset: (word * 8) as u64,
        align: 3,
        memory_index: 0,
    }
}

fn load(f: &mut Function, word: usize) {
    f.instructions().i32_const(0).i64_load(address(word));
}

fn mark(f: &mut Function, bit: u64) {
    f.instructions().i32_const(0);
    load(f, TRACE);
    f.instructions()
        .i64_const(bit as i64)
        .i64_or()
        .i64_store(address(TRACE));
}

impl<'a> Builder<'a> {
    fn build(
        program: &'a Program,
        metadata: &'a RuntimeMetadata,
        id: u32,
    ) -> Option<(CallPlan, Vec<u8>)> {
        if !metadata.frame_global_initializers.is_empty() {
            return None;
        }
        let mut builder = Self {
            program,
            metadata,
            plan: CallPlan::default(),
            functions: Vec::new(),
            path: Vec::new(),
            indices: Vec::new(),
            ops_left: 128,
            current_bit: 0,
        };
        let mut root = Function::new([(3, ValType::I64)]);
        builder.bind(id, true, &mut root)?;
        builder.body(id, Entry::Root, &mut root)?;
        // The entry wrapper writes the result without a JS BigInt conversion.
        let index = builder.functions.len() as u32;
        builder.functions.push(root);
        let mut wrapper = Function::new([]);
        wrapper
            .instructions()
            .i32_const(0)
            .call(index)
            .i64_store(address(RESULT))
            .end();
        let mut types = TypeSection::new();
        types.ty().function([], [ValType::I64]);
        types.ty().function([], []);
        let mut imports = ImportSection::new();
        imports.import(
            "jit",
            "scratch",
            EntityType::Memory(MemoryType {
                minimum: 1,
                maximum: Some(1),
                memory64: false,
                shared: false,
                page_size_log2: None,
            }),
        );
        let mut functions = FunctionSection::new();
        let mut code = CodeSection::new();
        for f in &builder.functions {
            functions.function(0);
            code.function(f);
        }
        functions.function(1);
        code.function(&wrapper);
        let mut module = Module::new();
        module
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(ExportSection::new().export("run", ExportKind::Func, index + 1))
            .section(&code);
        Some((builder.plan, module.finish()))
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
        owner: &brera_core::Function,
        target: &VariableTarget,
        bit: u64,
        param: Option<usize>,
    ) -> Option<usize> {
        let slot = self.slot(target.variable, &target.indices)?;
        if !owner.local_variables.contains(&slot.id)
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
        match code.as_slice() {
            [ExprOp::Int(i)] => Some(Index::Fixed(*i)),
            [ExprOp::Load(id)] => {
                let slot = self.slot(*id, &[])?;
                self.indices
                    .iter()
                    .find_map(|(s, key)| (*s == slot).then_some(*key))
            }
            [
                ExprOp::Load(id),
                ExprOp::Int(n),
                ExprOp::Binary(BinaryOp::Add),
            ] => {
                let slot = self.slot(*id, &[])?;
                self.indices.iter().find_map(|(s, key)| match key {
                    Index::Argument(i, offset) if *s == slot => {
                        Some(Index::Argument(*i, offset.wrapping_add(*n)))
                    }
                    _ => None,
                })
            }
            _ => None,
        }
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
        if let [ExprOp::Int(right), ExprOp::BinaryRightFirst(x)] = code.as_slice()
            && *right > 0
        {
            self.expr(&x.left, f)?;
            f.instructions().i64_const(*right);
            f.instruction(&match x.operation {
                BinaryOp::Div => Op::I64DivS,
                BinaryOp::Rem => Op::I64RemS,
                _ => return None,
            });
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
                    if b.builtin == builtin_id::INRANGE && b.arguments.len() == 3 =>
                {
                    for arg in &b.arguments {
                        self.expr(arg, f)?;
                    }
                    f.instructions()
                        .local_set(2)
                        .local_set(1)
                        .local_tee(0)
                        .local_get(1)
                        .i64_ge_s()
                        .local_get(0)
                        .local_get(2)
                        .i64_le_s()
                        .i32_and()
                        .i64_extend_i32_u();
                    self.plan.builtins.push((self.current_bit, b.builtin));
                }
                _ => arithmetic(op, f)?,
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
            f.instructions().i32_const(0);
            self.expr(arg.as_ref()?, f)?;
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
            f.instructions().call(index);
        }
        self.current_bit = caller_bit;
        Some(())
    }

    fn bind(&mut self, id: u32, root: bool, f: &mut Function) -> Option<()> {
        let fun = self.program.function(id)?;
        if fun.parameters.len() > 8 {
            return None;
        }
        let entry = 1u64.checked_shl(self.plan.steps)?;
        let mut words = SmallVec::<[usize; 8]>::new();
        if root {
            self.plan.arity = fun.parameters.len();
        }
        for (i, param) in fun.parameters.iter().enumerate() {
            let word = self.write(fun, &param.target, entry, root.then_some(i))?;
            if !root {
                words.push(word);
            }
        }
        for word in words.into_iter().rev() {
            f.instructions().i64_store(address(word));
        }
        Some(())
    }

    fn body(&mut self, id: u32, kind: Entry, f: &mut Function) -> Option<()> {
        let fun = self.program.function(id)?;
        if !fun.callable
            || fun.event
            || fun.return_type != Some(ValueType::Integer)
            || self.path.contains(&id)
            || self.path.len() >= MAX_DEPTH
            || !fun.temporary_variables.is_empty()
            || fun.parameters.len() > 8
            || fun.end.checked_sub(fun.entry)? as usize > MAX_STEPS
            || fun.local_variables.iter().any(|&v| {
                let l = &self.program.variable_layouts[v as usize];
                l.dynamic || l.reference
            })
        {
            return None;
        }
        self.path.push(id);
        let root = matches!(kind, Entry::Root);
        let mut labels = Vec::new();
        if !matches!(kind, Entry::Inline) {
            for pc in fun.entry..fun.end {
                if let Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } =
                    self.program.code.get(pc as usize)?
                {
                    if *target <= pc || *target >= fun.end {
                        return None;
                    }
                    labels.push(*target);
                }
            }
            labels.sort_unstable();
            labels.dedup();
            for _ in &labels {
                f.instructions().block(BlockType::Empty);
            }
        }
        let mut unconditional = root;
        for pc in fun.entry..fun.end {
            if labels.first() == Some(&pc) {
                labels.remove(0);
                f.instructions().end();
            }
            let bit = 1u64.checked_shl(self.plan.steps)?;
            self.current_bit = bit;
            self.plan.steps += 1;
            if pc == fun.entry {
                self.plan.entries.push((bit, id, kind));
            }
            if let Some(builtin) = self.metadata.instruction_builtins[pc as usize] {
                self.plan.builtins.push((bit, u32::from(builtin.get() - 1)));
            }
            mark(f, bit);
            match self.program.code.get(pc as usize)? {
                Instruction::Set(x) => {
                    let slot = self.slot(x.target.variable, &x.target.indices)?;
                    f.instructions().i32_const(0);
                    self.expr(&x.value, f)?;
                    let word = self.write(fun, &x.target, bit, None)?;
                    f.instructions().i64_store(address(word));
                    if unconditional && let Some(index) = self.index(&x.value) {
                        self.indices.push((slot, index));
                    }
                }
                Instruction::JumpIfFalse {
                    condition, target, ..
                } => {
                    self.expr(condition, f)?;
                    f.instructions()
                        .i64_eqz()
                        .br_if(labels.binary_search(target).ok()? as u32);
                    unconditional = false;
                }
                Instruction::Jump { target, .. } => {
                    f.instructions()
                        .br(labels.binary_search(target).ok()? as u32);
                    unconditional = false;
                }
                Instruction::Return {
                    values,
                    function_value: true,
                    ..
                } => {
                    match values.as_ref() {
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
                _ => return None,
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
            self.function_result = Value::Int(result);
            machine
                .push_value(Value::Int(result))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
    }

    fn compiled_call(&mut self, id: u32, args: &PreparedCallArguments) -> Option<i64> {
        if self.jit.fuel < 2
            || self.debugger.is_some()
            || cfg!(feature = "vm-profile")
            || !self.data.reference_storage_bindings.is_empty()
            || !self.data.reference_bindings.is_empty()
        {
            return None;
        }
        match self
            .jit
            .functions
            .observe(&self.program, &self.metadata, id)
        {
            Ok(true) => {}
            Ok(false) => return None,
            Err(_) => {
                self.jit.failures += 1;
                return None;
            }
        }
        let compiled = &self.jit.functions.ready[&id];
        let plan = &compiled.plan;
        // Leave a scheduler boundary after RETURNF. A shorter slice runs in the interpreter.
        if plan.arity != args.len() || plan.steps >= self.jit.fuel {
            return None;
        }
        self.validate_frame_replacements(self.current_function)
            .ok()?;
        let mut words = [0; WORDS];
        plan.prepare(self, args, &mut words)?;
        if invoke(&compiled.run, &mut words[..FIRST + plan.inputs.len()]).is_err() {
            self.jit.failures += 1;
            self.jit.functions.heat[id as usize] = DISABLED;
            self.jit.functions.ready.remove(&id);
            return None;
        }
        let mask = words[TRACE] as u64;
        self.jit.fuel -= mask.count_ones();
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
        for (slot, value) in stores {
            self.set_internal_resolved(slot.id, slot.index.as_slice().to_vec(), Value::Int(value));
        }
        Some(words[RESULT])
    }
}
