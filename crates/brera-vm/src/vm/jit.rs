use super::*;
mod builtins;
mod cost;
mod function;
#[cfg(feature = "vm-profile")]
mod profile;
mod rows;
mod sites;
use sites::Site;
use variables::Slot;
use wasm_bindgen::prelude::*;
use wasm_encoder::{
    BlockType, CodeSection, EntityType, ExportKind, ExportSection, Function, FunctionSection,
    ImportSection, Instruction as Op, MemArg, MemoryType, Module, TypeSection, ValType,
};

#[wasm_bindgen(module = "/src/vm/jit.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = compile)]
    fn instantiate(bytes: &[u8], memory: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    fn invoke(run: &JsValue, ptr: *mut i64) -> Result<(), JsValue>;
}

fn compile(bytes: &[u8]) -> Result<JsValue, JsValue> {
    instantiate(bytes, wasm_bindgen::memory())
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = debug)]
    fn log(message: &str);

    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn now() -> f64;
}

const MAX_STEPS: usize = 256;
const MAX_KERNELS: usize = 128;
const HOT: u8 = 128;
const DISABLED: u8 = u8::MAX;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) enabled: bool,
    scratch: Vec<i64>,
    blocks: u64,
    expressions: u64,
    specialized: u64,
    pub(super) retired: u64,
    #[cfg(feature = "vm-profile")]
    decisions: Vec<String>,
    #[cfg(feature = "vm-profile")]
    timings: HashMap<Site, profile::Timings>,
    pub(super) sites: sites::Sites,
    reported_attempts: u64,
    #[cfg(feature = "vm-profile")]
    skips: profile::Skips,
    pub(super) fuel: u32,
    calls: u64,
    direct: u64,
    inlined: u64,
    iterations: u64,
    failures: u32,
}

impl Cache {
    pub(super) fn report(&mut self, _program: &Program) {
        #[cfg(feature = "vm-profile")]
        self.report_profile(_program);
        if self.calls != 0
            || self.iterations != 0
            || self.failures != 0
            || self.expressions != 0
            || self.blocks != 0
            || self.retired != 0
            || self.reported_attempts != self.sites.stats.attempts
        {
            let (outstanding, unmeasured) = self.sites.costs();
            let stats = &self.sites.stats;
            let compile = stats.compile_ms;
            self.reported_attempts = stats.attempts;
            log(&format!(
                "BRERA_JIT compiled={} calls={} direct={} inlined={} iterations={} failures={} blocks={} expressions={} specialized={} retired={} compile_ms={compile:.2} unrecovered_ms={outstanding:.2} attempts_total={} compiled_total={} rejected_total={} misses_total={} retired_total={} unmeasured_ms={unmeasured:.2} loop_pairs_total={}",
                self.sites.ready.len(),
                self.calls,
                self.direct,
                self.inlined,
                self.iterations,
                self.failures,
                self.blocks,
                self.expressions,
                self.specialized,
                self.retired,
                stats.attempts,
                stats.compiled,
                stats.failed,
                stats.fallbacks,
                stats.retired,
                stats.loop_pairs
            ));
            self.calls = 0;
            self.direct = 0;
            self.inlined = 0;
            self.iterations = 0;
            self.failures = 0;
            self.blocks = 0;
            self.expressions = 0;
            self.specialized = 0;
            self.retired = 0;
        }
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

impl Vm {
    pub fn set_jit_enabled(&mut self, enabled: bool) {
        if self.jit.enabled != enabled {
            self.jit = Cache {
                enabled,
                ..Cache::default()
            };
        }
    }
}

pub(super) fn can_start_block(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Set(_)
            | Instruction::Add(_)
            | Instruction::Update(_)
            | Instruction::JumpIfFalse { .. }
    )
}

fn memory_import() -> ImportSection {
    let mut imports = ImportSection::new();
    imports.import(
        "jit",
        "memory",
        EntityType::Memory(MemoryType {
            minimum: 0,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        }),
    );
    imports
}

fn address(word: usize) -> MemArg {
    MemArg {
        offset: (word * 8) as u64,
        align: 3,
        memory_index: 0,
    }
}

fn module(callees: &[Function], entry: &Function) -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I64]);
    types.ty().function([ValType::I32], []);
    let mut functions = FunctionSection::new();
    let mut code = CodeSection::new();
    for function in callees {
        functions.function(0);
        code.function(function);
    }
    functions.function(1);
    code.function(entry);
    let mut module = Module::new();
    module
        .section(&types)
        .section(&memory_import())
        .section(&functions)
        .section(ExportSection::new().export("run", ExportKind::Func, callees.len() as u32))
        .section(&code);
    module.finish()
}

struct Branches {
    targets: Vec<u32>,
    reachable: Vec<bool>,
    first: u32,
}

impl Branches {
    // Static SELECTCASE dispatch bypasses the bytecode for linear case tests.
    fn scan(program: &Program, range: std::ops::Range<u32>, exit: Option<u32>) -> Option<Self> {
        Self::scan_selected(program, range, exit, None)
    }

    fn scan_selected(
        program: &Program,
        range: std::ops::Range<u32>,
        exit: Option<u32>,
        selected: Option<(u32, u32)>,
    ) -> Option<Self> {
        if range.len() > MAX_STEPS && (selected.is_none() || range.len() > 4096) {
            return None;
        }
        let mut reachable = vec![false; range.len()];
        let mut targets = Vec::new();
        let mut fallthrough = true;
        for pc in range.clone() {
            let index = (pc - range.start) as usize;
            if !fallthrough && !reachable[index] {
                continue;
            }
            reachable[index] = true;
            let mut push = |target: u32| {
                if Some(target) != exit {
                    if target <= pc || target >= range.end {
                        return None;
                    }
                    reachable[(target - range.start) as usize] = true;
                    targets.push(target);
                }
                Some(())
            };
            fallthrough = match program.code.get(pc as usize)? {
                Instruction::Jump { target, .. } => {
                    push(*target)?;
                    false
                }
                Instruction::JumpIfFalse { target, .. } => {
                    push(*target)?;
                    true
                }
                Instruction::SelectDispatch(_) if selected.is_some_and(|(at, _)| at == pc) => {
                    push(selected?.1)?;
                    false
                }
                Instruction::SelectDispatch(x) => {
                    if x.integers.len() + x.strings.len() > 64 {
                        return None;
                    }
                    for case in &x.integers {
                        push(case.target)?;
                    }
                    for case in &x.strings {
                        push(case.target)?;
                    }
                    push(x.fallback)?;
                    false
                }
                Instruction::Return { .. } => false,
                _ => true,
            };
        }
        targets.sort_unstable();
        targets.dedup();
        Some(Self {
            targets,
            reachable,
            first: range.start,
        })
    }

    fn open(&self, f: &mut Function) {
        for _ in &self.targets {
            f.instructions().block(BlockType::Empty);
        }
    }

    fn enter(&mut self, pc: u32, f: &mut Function) -> bool {
        if self.targets.first() == Some(&pc) {
            self.targets.remove(0);
            f.instructions().end();
        }
        self.reachable[(pc - self.first) as usize]
    }

    fn depth(&self, pc: u32) -> Option<u32> {
        self.targets.binary_search(&pc).ok().map(|i| i as u32)
    }
}

fn numeric_op(
    op: &ExprOp,
    base: u32,
    f: &mut Function,
    mut branch: impl FnMut(&ExprCode, &mut Function, Option<bool>) -> Option<()>,
) -> Option<()> {
    match op {
        ExprOp::BinaryRightFirst(x) => {
            branch(&x.left, f, None)?;
            f.instructions().local_set(base).local_set(base + 1);
            // Wasm remainder accepts MIN % -1, but the VM reports overflow.
            if x.operation == BinaryOp::Rem {
                f.instructions()
                    .local_get(base)
                    .i64_const(i64::MIN)
                    .i64_eq()
                    .local_get(base + 1)
                    .i64_const(-1)
                    .i64_eq()
                    .i32_and()
                    .if_(BlockType::Empty)
                    .unreachable()
                    .end();
            }
            f.instructions().local_get(base).local_get(base + 1);
            f.instruction(&match x.operation {
                BinaryOp::Div => Op::I64DivS,
                BinaryOp::Rem => Op::I64RemS,
                _ => return None,
            });
        }
        ExprOp::Ternary(x) => {
            f.instructions()
                .i64_eqz()
                .if_(BlockType::Result(ValType::I64));
            branch(&x.no, f, Some(false))?;
            f.instructions().else_();
            branch(&x.yes, f, Some(true))?;
            f.instructions().end();
        }
        ExprOp::LogicalAnd(right)
        | ExprOp::LogicalOr(right)
        | ExprOp::LogicalNand(right)
        | ExprOp::LogicalNor(right) => {
            let or = matches!(op, ExprOp::LogicalOr(_) | ExprOp::LogicalNor(_));
            let invert = matches!(op, ExprOp::LogicalNand(_) | ExprOp::LogicalNor(_));
            f.instructions().i64_eqz();
            if or {
                f.instructions().i32_eqz();
            }
            f.instructions()
                .if_(BlockType::Result(ValType::I64))
                .i64_const(i64::from(or ^ invert))
                .else_();
            branch(right, f, Some(!or))?;
            f.instructions().i64_eqz();
            if !invert {
                f.instructions().i32_eqz();
            }
            f.instructions().i64_extend_i32_u().end();
        }
        _ => arithmetic(op, f)?,
    }
    Some(())
}
