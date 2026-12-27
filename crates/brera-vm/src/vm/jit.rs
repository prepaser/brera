use super::*;
mod function;
use wasm_bindgen::prelude::*;
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection,
    Instruction as Op, Module, TypeSection, ValType,
};

#[wasm_bindgen(module = "/src/vm/jit.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn compile(bytes: &[u8]) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    fn invoke(run: &JsValue, values: &mut [i64]) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    fn iterate(run: &JsValue, limit: u32, values: &mut [i64]) -> Result<u32, JsValue>;
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = debug)]
    fn log(message: &str);
}

const MAX_SLOTS: usize = 8;
const MAX_KERNELS: usize = 128;
const HOT: u8 = 128;
const DISABLED: u8 = u8::MAX;

#[derive(Default)]
pub(super) struct Cache {
    hits: Vec<u8>,
    kernels: HashMap<u32, Kernel>,
    functions: function::Functions,
    pub(super) fuel: u32,
    calls: u64,
    direct: u64,
    inlined: u64,
    iterations: u64,
    failures: u32,
}

impl Cache {
    fn observe(&mut self, program: &Program, metadata: &RuntimeMetadata, pc: u32) -> Option<()> {
        if self.hits.is_empty() {
            self.hits.resize(program.code.len(), 0);
        }
        let hit = self.hits.get_mut(pc as usize)?;
        if *hit < HOT {
            *hit += 1;
            if *hit < HOT {
                return None;
            }
            *hit = DISABLED;
            if self.kernels.len() >= MAX_KERNELS {
                return None;
            }
            let (plan, bytes) = lower(program, pc)?;
            if (pc + 1..pc + plan.cost).any(|index| metadata.for_header_steps.contains_key(&index))
            {
                return None;
            }
            let Ok(run) = compile(&bytes) else {
                self.failures += 1;
                return None;
            };
            self.kernels.insert(pc, Kernel { plan, run });
            *hit = HOT;
        }
        if *hit == DISABLED {
            return None;
        }
        Some(())
    }

    fn disable(&mut self, pc: u32) {
        self.hits[pc as usize] = DISABLED;
        self.kernels.remove(&pc);
        self.failures += 1;
    }

    pub(super) fn report(&mut self) {
        if self.calls != 0 || self.iterations != 0 || self.failures != 0 {
            log(&format!(
                "BRERA_JIT compiled={} calls={} direct={} inlined={} iterations={} failures={}",
                self.kernels.len() + self.functions.len(),
                self.calls,
                self.direct,
                self.inlined,
                self.iterations,
                self.failures
            ));
            self.calls = 0;
            self.direct = 0;
            self.inlined = 0;
            self.iterations = 0;
            self.failures = 0;
        }
    }
}

struct Kernel {
    plan: Plan,
    run: JsValue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Slot {
    id: VariableId,
    index: Option<i64>,
}

#[derive(Default)]
struct Plan {
    slots: Vec<Slot>,
    writes: Vec<usize>,
    cost: u32,
}

impl Slot {
    fn fixed(program: &Program, id: VariableId, indices: &[ExprCode], write: bool) -> Option<Self> {
        let layout = program.variable_layouts.get(id as usize)?;
        if layout.character
            || layout.reference
            || layout.forbidden
            || (write && layout.constant)
            || layout.computed != brera_core::ComputedVariable::None
            || layout.value_type != ValueType::Integer
        {
            return None;
        }
        let index = match (layout.dimensions.as_slice(), indices) {
            ([], []) => None,
            ([len], []) if *len > 0 => Some(0),
            ([len], [code]) => {
                let [ExprOp::Int(i)] = code.as_slice() else {
                    return None;
                };
                if !(0..i64::from(*len)).contains(i) {
                    return None;
                }
                Some(*i)
            }
            _ => return None,
        };
        Some(Self { id, index })
    }
}

impl Plan {
    fn slot(
        &mut self,
        program: &Program,
        id: VariableId,
        indices: &[ExprCode],
        write: bool,
    ) -> Option<u32> {
        let key = Slot::fixed(program, id, indices, write)?;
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
        if write && !self.writes.contains(&i) {
            self.writes.push(i);
        }
        Some(1 + i as u32)
    }

    fn target(&mut self, program: &Program, target: &VariableTarget, write: bool) -> Option<u32> {
        self.slot(program, target.variable, &target.indices, write)
    }

    fn emit(&mut self, program: &Program, code: &ExprCode, f: &mut Function) -> Option<()> {
        if code.len() > 64 {
            return None;
        }
        for op in code {
            let instruction = match op {
                ExprOp::Load(id) => Op::LocalGet(self.slot(program, *id, &[], false)?),
                ExprOp::LoadIndexed(x) => {
                    Op::LocalGet(self.slot(program, x.variable, &x.indices, false)?)
                }
                _ => {
                    arithmetic(op, f)?;
                    continue;
                }
            };
            f.instruction(&instruction);
        }
        Some(())
    }

    fn counted_loop(&mut self, program: &Program, pc: u32) -> Option<Function> {
        let Instruction::JumpIfLoopEnd(test) = program.code.get(pc as usize)? else {
            return None;
        };
        self.cost = test.target.checked_sub(pc)?;
        if !(3..=24).contains(&self.cost) {
            return None;
        }
        let last = test.target as usize - 1;
        if !matches!(program.code.get(last)?, Instruction::Jump{target,..} if *target==pc) {
            return None;
        }
        let current = self.target(program, &test.variable, false)?;
        let end = self.target(program, &test.end, false)?;
        let step = self.target(program, &test.step, false)?;
        // Parameter zero is the number of whole iterations left in the VM budget.
        let mut f = Function::new([]);
        f.instructions()
            .block(BlockType::Empty)
            .loop_(BlockType::Empty)
            .local_get(0)
            .i32_eqz()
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
            .br_if(1);
        for index in pc as usize + 1..last {
            let (target, code, add) = match program.code.get(index)? {
                Instruction::Set(x) => (&x.target, &x.value, false),
                Instruction::Add(x) => (&x.target, &x.value, true),
                Instruction::Update(x) if x.operation == BinaryOp::Add => {
                    (&x.target, &x.value, true)
                }
                _ => return None,
            };
            let slot = self.target(program, target, true)?;
            if slot == step || slot == end {
                return None;
            }
            if add {
                f.instruction(&Op::LocalGet(slot));
            }
            self.emit(program, code, &mut f)?;
            if add {
                f.instruction(&Op::I64Add);
            }
            f.instruction(&Op::LocalSet(slot));
        }
        f.instructions()
            .local_get(0)
            .i32_const(1)
            .i32_sub()
            .local_set(0)
            .br(0)
            .end()
            .end();
        for i in 0..=self.slots.len() as u32 {
            f.instruction(&Op::LocalGet(i));
        }
        Some(f)
    }
}

fn lower(program: &Program, pc: u32) -> Option<(Plan, Vec<u8>)> {
    let mut plan = Plan::default();
    let mut f = plan.counted_loop(program, pc)?;
    f.instruction(&Op::End);
    let mut module = Module::new();
    let mut types = TypeSection::new();
    let inputs = std::iter::repeat_n(ValType::I64, plan.slots.len());
    let mut signature = vec![ValType::I32];
    signature.extend(inputs);
    types
        .ty()
        .function(signature.iter().copied(), signature.iter().copied());
    module.section(&types);
    module.section(FunctionSection::new().function(0));
    module.section(ExportSection::new().export("run", ExportKind::Func, 0));
    module.section(CodeSection::new().function(&f));
    Some((plan, module.finish()))
}

impl Vm {
    fn jit_values(&self, plan: &Plan) -> Option<[i64; MAX_SLOTS]> {
        let mut values = [0; MAX_SLOTS];
        for (value, slot) in values.iter_mut().zip(&plan.slots) {
            if self.is_reference_storage_bound(slot.id) {
                return None;
            }
            *value = self.plain_integer_at(slot.id, slot.index.as_slice())?;
        }
        Some(values)
    }

    pub(super) fn run_jit_loop(&mut self, pc: u32, remaining: &mut u32) -> bool {
        if cfg!(feature = "vm-profile")
            || self.debugger.is_some()
            || !self.pending_expressions.is_empty()
            || self
                .jit
                .observe(&self.program, &self.metadata, pc)
                .is_none()
        {
            return false;
        }
        let kernel = &self.jit.kernels[&pc];
        let cost = kernel.plan.cost;
        let limit = (*remaining + 1) / cost;
        if limit == 0 {
            return false;
        }
        let Some(mut values) = self.jit_values(&kernel.plan) else {
            return false;
        };
        let slots = &kernel.plan.slots;
        // A transient nonzero write can materialize a sparse array and change snapshot bytes.
        if kernel.plan.writes.iter().any(|&i| {
            let slot = slots[i];
            slot.index.is_some() && self.data.dense_variables[slot.id as usize].is_none()
        }) {
            return false;
        }
        let Ok(count) = iterate(&kernel.run, limit, &mut values[..slots.len()]) else {
            self.jit.disable(pc);
            return false;
        };
        if count == 0 {
            return false;
        }
        let writes = kernel
            .plan
            .writes
            .iter()
            .map(|&i| (slots[i], values[i]))
            .collect::<SmallVec<[_; MAX_SLOTS]>>();
        // Every instruction in the straight-line body ran, including the NEXT command.
        for index in pc + 1..pc + cost {
            if let Some(id) = self.instruction_builtins[index as usize] {
                self.record_builtin(u32::from(id.get() - 1));
            }
        }
        for (slot, value) in writes {
            self.set_internal_resolved(slot.id, slot.index.as_slice().to_vec(), Value::Int(value));
        }
        self.jit.iterations += u64::from(count);
        *remaining -= count * cost - 1;
        self.pc = pc;
        true
    }
}

fn arithmetic(op: &ExprOp, f: &mut Function) -> Option<()> {
    let instruction = match op {
        ExprOp::Int(value) => Op::I64Const(*value),
        ExprOp::Unary(UnaryOp::Pos) => return Some(()),
        ExprOp::Unary(UnaryOp::Not) => {
            f.instruction(&Op::I64Eqz);
            Op::I64ExtendI32U
        }
        ExprOp::Unary(UnaryOp::Neg) => {
            f.instruction(&Op::I64Const(-1));
            Op::I64Mul
        }
        ExprOp::Unary(UnaryOp::BitNot) => {
            f.instruction(&Op::I64Const(-1));
            Op::I64Xor
        }
        ExprOp::Binary(op) => match op {
            BinaryOp::Add => Op::I64Add,
            BinaryOp::Sub => Op::I64Sub,
            BinaryOp::Mul => Op::I64Mul,
            BinaryOp::BitAnd => Op::I64And,
            BinaryOp::BitOr => Op::I64Or,
            BinaryOp::BitXor => Op::I64Xor,
            BinaryOp::ShiftLeft => Op::I64Shl,
            BinaryOp::ShiftRight => Op::I64ShrS,
            _ => {
                f.instruction(&match op {
                    BinaryOp::Equal => Op::I64Eq,
                    BinaryOp::NotEqual => Op::I64Ne,
                    BinaryOp::Less => Op::I64LtS,
                    BinaryOp::LessEqual => Op::I64LeS,
                    BinaryOp::Greater => Op::I64GtS,
                    BinaryOp::GreaterEqual => Op::I64GeS,
                    _ => return None,
                });
                Op::I64ExtendI32U
            }
        },
        _ => return None,
    };
    f.instruction(&instruction);
    Some(())
}
