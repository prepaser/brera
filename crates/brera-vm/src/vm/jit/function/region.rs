use super::*;

pub(in crate::vm::jit) const WIDTH: u32 = 64;

enum Op<'a> {
    Assign(&'a Instruction),
    Test(&'a ExprCode, u32),
    Jump(u32),
    Fallthrough,
}

struct Region<'a> {
    ops: Vec<Option<Op<'a>>>,
    targets: Vec<u32>,
    start: u32,
    mask: u64,
}

impl<'a> Region<'a> {
    fn scan(builder: &Builder<'a>, start: u32, limit: u32) -> Self {
        let mut ops = Vec::new();
        let mut edges = 1u64;
        let mut targets = Vec::new();
        let mut mask = 0;
        for pc in start..limit {
            let bit = 1 << (pc - start);
            if edges & bit == 0 {
                if edges < bit {
                    break;
                }
                ops.push(None);
                continue;
            }
            if builder.metadata.for_header_steps.contains_key(&pc) {
                break;
            }
            let op = match builder.program.code.get(pc as usize) {
                Some(Instruction::JumpIfFalse {
                    condition, target, ..
                }) => match condition.as_slice() {
                    [ExprOp::Int(0)] => Op::Jump(*target),
                    [ExprOp::Int(_)] => Op::Fallthrough,
                    _ => Op::Test(condition, *target),
                },
                Some(Instruction::Jump { target, .. }) => Op::Jump(*target),
                Some(ins) if can_start_block(ins) => Op::Assign(ins),
                _ => break,
            };
            if let Op::Jump(target) | Op::Test(_, target) = op
                && target > pc
                && target < limit
            {
                targets.push(target);
                edges |= 1 << (target - start);
            }
            if !matches!(op, Op::Jump(_)) {
                edges |= bit << 1;
            }
            ops.push(Some(op));
            mask |= bit;
        }
        while ops.last().is_some_and(Option::is_none) {
            ops.pop();
        }
        let end = start + ops.len() as u32;
        targets.retain(|&pc| pc < end);
        targets.sort_unstable();
        targets.dedup();
        Self {
            ops,
            targets,
            start,
            mask,
        }
    }
}

impl Builder<'_> {
    pub(in crate::vm::jit) fn block(&mut self, start: u32, limit: u32) -> Option<Vec<u8>> {
        let region = Region::scan(self, start, limit);
        let end = region.start + region.ops.len() as u32;
        let mut f = numeric_function();
        let mut targets = region.targets.as_slice();
        for _ in targets {
            f.instructions().block(BlockType::Empty);
        }
        let mut straight = true;
        let mut arms: Option<guard::Arms> = None;
        let mut trace = super::trace::Trace::default();
        for (offset, op) in region.ops.into_iter().enumerate() {
            let Some(op) = op else { continue };
            let pc = start + offset as u32;
            self.guard = arms.as_ref().and_then(|arm| arm.at(pc));
            if targets.first() == Some(&pc) {
                trace.split();
                f.instructions().end();
                targets = &targets[1..];
                self.indices.clear();
            }
            let counter = trace.step(
                self,
                pc,
                &mut f,
                matches!(&op, Op::Assign(_) | Op::Fallthrough),
            )?;
            match op {
                Op::Assign(ins) => self.assignment(None, ins, counter, &mut f, straight)?,
                Op::Test(_, target) | Op::Jump(target) => {
                    let conditional = if let Op::Test(code, _) = op {
                        if straight {
                            arms = self.arms(code, pc, target, end);
                        }
                        self.expr(code, &mut f)?;
                        f.instructions().i64_eqz();
                        true
                    } else {
                        false
                    };
                    straight = false;
                    if let Ok(depth) = targets.binary_search(&target) {
                        if conditional {
                            f.instructions().br_if(depth as u32);
                        } else {
                            f.instructions().br(depth as u32);
                        }
                    } else {
                        if conditional {
                            f.instructions().if_(BlockType::Empty);
                        }
                        f.instructions().i64_const(i64::from(target)).return_();
                        if conditional {
                            f.instructions().end();
                        }
                    }
                }
                Op::Fallthrough => {}
            }
            self.plan.end = Some(pc + 1);
        }
        if region.mask == 0
            || (self.plan.entries.is_empty()
                && region.mask.count_ones() < 5
                && MAX_EXPR_OPS - self.ops_left < 16)
        {
            self.reason = "short block";
            self.plan.end = None;
            return None;
        }
        if !self.plan.entries.is_empty() && !self.metadata.frame_global_initializers.is_empty() {
            self.plan.end = None;
            return None;
        }
        self.plan.region = region.mask;
        f.instructions().i64_const(i64::from(end)).end();
        Some(self.finish(f))
    }
}
