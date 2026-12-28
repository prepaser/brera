use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Guard {
    left: Index,
    op: BinaryOp,
    right: Index,
    expected: bool,
}

impl Guard {
    pub(super) fn active(self, vm: &Vm, args: &[Option<PreparedCallArgument>]) -> Option<bool> {
        let left = self.left.resolve(vm, args)?;
        let right = self.right.resolve(vm, args)?;
        let value = Vm::integer_operation(self.op, left, right).ok()?;
        Some((value != 0) == self.expected)
    }
}

pub(super) struct Arms {
    guard: Guard,
    target: u32,
    end: u32,
}

impl Arms {
    pub(super) fn at(&self, pc: u32) -> Option<Guard> {
        (pc < self.end).then_some(Guard {
            expected: pc < self.target,
            ..self.guard
        })
    }
}

impl Builder<'_> {
    pub(super) fn input_guard(&self, code: &[ExprOp], expected: bool) -> Option<Guard> {
        if self.plan.counted.is_some() {
            return None;
        }
        // The condition is on top of the stack, possibly above operands of a parent expression.
        let (left, op, right) = match code {
            [.., a, b, ExprOp::Binary(op)] => (
                self.index(std::slice::from_ref(a))?,
                *op,
                self.index(std::slice::from_ref(b))?,
            ),
            [.., a, ExprOp::Unary(UnaryOp::Not)] => (
                self.index(std::slice::from_ref(a))?,
                BinaryOp::Equal,
                Index::Fixed(0),
            ),
            [.., a] => (
                self.index(std::slice::from_ref(a))?,
                BinaryOp::NotEqual,
                Index::Fixed(0),
            ),
            [] => return None,
        };
        Some(Guard {
            left,
            op,
            right,
            expected,
        })
    }

    // Only the first split on a straight path dominates both arms.
    pub(super) fn arms(&self, code: &ExprCode, pc: u32, target: u32, end: u32) -> Option<Arms> {
        if target <= pc {
            return None;
        }
        let guard = self.input_guard(code, true)?;
        // With no exit from the first arm, the jump target is a join.
        let mut join = target;
        for index in pc + 1..target.min(end) {
            match self.program.code.get(index as usize)? {
                Instruction::Return { .. } => {
                    join = end;
                    break;
                }
                Instruction::Jump { target, .. } => {
                    join = *target;
                    break;
                }
                Instruction::JumpIfFalse { .. } | Instruction::SelectDispatch(_) => break,
                _ => {}
            }
        }
        Some(Arms {
            guard,
            target,
            end: join,
        })
    }
}
