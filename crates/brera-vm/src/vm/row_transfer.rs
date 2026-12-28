use super::*;
use variables::Slot;

const LOOP_COST: u32 = 4;

#[derive(Clone, Copy, Debug)]
enum Scalar {
    Constant(i64),
    Cell(Slot),
}

#[derive(Clone, Copy, Debug)]
struct Index {
    owner: Scalar,
    offset: i64,
    length: u32,
}

#[derive(Clone, Copy, Debug)]
enum Source {
    Scalar(Scalar),
    Character { variable: VariableId, index: Index },
}

#[derive(Clone, Copy, Debug)]
enum Operation {
    Set,
    Add,
    Sub,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    counter: Slot,
    end: Slot,
    step: Slot,
    destination: VariableId,
    destination_index: Index,
    source: Source,
    operation: Operation,
}

fn loaded_cell(program: &Program, op: &ExprOp) -> Option<Slot> {
    match op {
        ExprOp::Load(id) => Slot::fixed(program, *id, &[], false),
        ExprOp::LoadIndexed(indexed) => {
            Slot::fixed(program, indexed.variable, &indexed.indices, false)
        }
        _ => None,
    }
}

impl Scalar {
    fn parse(program: &Program, code: &[ExprOp], counter: Slot) -> Option<Self> {
        match code {
            [ExprOp::Int(value)] => Some(Self::Constant(*value)),
            [op] => loaded_cell(program, op)
                .filter(|&slot| slot != counter)
                .map(Self::Cell),
            _ => None,
        }
    }

    fn read(self, vm: &Vm) -> Option<i64> {
        match self {
            Self::Constant(value) => Some(value),
            Self::Cell(cell) => vm.fixed_integer(cell),
        }
    }
}

fn index_offset(program: &Program, code: &ExprCode, counter: Slot) -> Option<i64> {
    match code.as_slice() {
        [op] if loaded_cell(program, op) == Some(counter) => Some(0),
        [ExprOp::Int(offset), op, ExprOp::Binary(BinaryOp::Add)]
        | [op, ExprOp::Int(offset), ExprOp::Binary(BinaryOp::Add)]
            if loaded_cell(program, op) == Some(counter) =>
        {
            Some(*offset)
        }
        _ => None,
    }
}

fn character_index(
    program: &Program,
    variable: VariableId,
    indices: &[ExprCode],
    counter: Slot,
    write: bool,
) -> Option<Index> {
    let layout = program.variable_layouts.get(variable as usize)?;
    if !layout.character
        || layout.reference
        || layout.forbidden
        || write && layout.constant
        || layout.computed != ComputedVariable::None
        || layout.value_type != ValueType::Integer
        || layout.dimensions.len() != 1
    {
        return None;
    }
    let [owner, index] = indices else { return None };
    Some(Index {
        owner: Scalar::parse(program, owner, counter)?,
        offset: index_offset(program, index, counter)?,
        length: layout.dimensions[0],
    })
}

pub(super) fn plan(program: &Program, pc: u32) -> Option<Plan> {
    let Instruction::JumpIfLoopEnd(test) = program.code.get(pc as usize)? else {
        return None;
    };
    if test.target != pc.checked_add(LOOP_COST)?
        || !test.end.indices.is_empty()
        || !test.step.indices.is_empty()
    {
        return None;
    }
    let counter = Slot::fixed(
        program,
        test.variable.variable,
        &test.variable.indices,
        true,
    )?;
    let end = Slot::fixed(program, test.end.variable, &[], false)?;
    let step = Slot::fixed(program, test.step.variable, &[], false)?;
    if counter == end || counter == step {
        return None;
    }
    let (target, value, operation) = match program.code.get(pc as usize + 1)? {
        Instruction::Set(assignment) => (&assignment.target, &assignment.value, Operation::Set),
        Instruction::Add(assignment) => (&assignment.target, &assignment.value, Operation::Add),
        Instruction::Update(assignment) => {
            let operation = match assignment.operation {
                BinaryOp::Add => Operation::Add,
                BinaryOp::Sub => Operation::Sub,
                _ => return None,
            };
            (&assignment.target, &assignment.value, operation)
        }
        _ => return None,
    };
    let Instruction::Add(increment) = program.code.get(pc as usize + 2)? else {
        return None;
    };
    if increment.target != test.variable
        || !matches!(increment.value.as_slice(), [ExprOp::Load(id)] if *id == test.step.variable)
        || !matches!(program.code.get(pc as usize + 3)?, Instruction::Jump { target, .. } if *target == pc)
    {
        return None;
    }
    let destination_index =
        character_index(program, target.variable, &target.indices, counter, true)?;
    let source = if let [ExprOp::LoadIndexed(x)] = value.as_slice()
        && let Some(index) = character_index(program, x.variable, &x.indices, counter, false)
    {
        Source::Character {
            variable: x.variable,
            index,
        }
    } else {
        Source::Scalar(Scalar::parse(program, value, counter)?)
    };
    Some(Plan {
        counter,
        end,
        step,
        destination: target.variable,
        destination_index,
        source,
        operation,
    })
}

impl Vm {
    fn row_owner(&self, owner: Scalar) -> Option<i64> {
        let value = owner.read(self)?;
        (0..i64::from(self.data.character_count))
            .contains(&value)
            .then_some(value)
    }

    fn row_integer(&self, variable: VariableId, indices: &[i64; 2]) -> Option<i64> {
        let value = if self.data.dense_variables[variable as usize].is_none() {
            self.data
                .indexed_variables
                .get(variable, indices)
                .or_else(|| self.data.sparse_defaults.get(variable, true, indices))
                .or_else(|| {
                    self.data
                        .variables
                        .get(variable as usize)
                        .filter(|value| matches!(value, Value::Int(_)))
                })
                .unwrap_or(&Value::Int(0))
        } else {
            self.get_resolved(variable, indices)
        };
        match value {
            Value::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn run_row_transfer(&mut self, plan: &Plan, pc: u32, remaining: &mut u32) -> bool {
        if self.debugger.is_some()
            || self.current_function.is_none()
            || self.is_reference_storage_bound(plan.destination)
            || matches!(plan.source, Source::Character { variable, .. } if self.is_reference_storage_bound(variable))
        {
            return false;
        }
        let limit = (u64::from(*remaining) + 1) / u64::from(LOOP_COST);
        if limit == 0 {
            return false;
        }
        let Some(mut counter) = self.fixed_integer(plan.counter) else {
            return false;
        };
        let Some(end) = self.fixed_integer(plan.end) else {
            return false;
        };
        let Some(step) = self.fixed_integer(plan.step) else {
            return false;
        };
        let Some(destination_owner) = self.row_owner(plan.destination_index.owner) else {
            return false;
        };
        if step == 0 {
            return false;
        }
        let source = match plan.source {
            Source::Scalar(value) => value.read(self),
            Source::Character { index, .. } => self.row_owner(index.owner),
        };
        let Some(source) = source else { return false };
        let sparse_destination = self.data.dense_variables[plan.destination as usize].is_none()
            && self.data.frame_dense_lengths[plan.destination as usize].is_none();
        let coalesce_counter = plan.counter.index.is_none()
            || self.data.dense_variables[plan.counter.id as usize].is_some();
        let mut completed = 0_u32;
        while u64::from(completed) < limit
            && if step > 0 {
                counter < end
            } else {
                counter > end
            }
        {
            let destination_index = counter.wrapping_add(plan.destination_index.offset);
            if !(0..i64::from(plan.destination_index.length)).contains(&destination_index) {
                break;
            }
            let current = match plan.operation {
                Operation::Set => 0,
                Operation::Add | Operation::Sub => {
                    let Some(value) =
                        self.row_integer(plan.destination, &[destination_owner, destination_index])
                    else {
                        break;
                    };
                    value
                }
            };
            let right = match plan.source {
                Source::Scalar(_) => source,
                Source::Character { variable, index } => {
                    let source_index = counter.wrapping_add(index.offset);
                    if !(0..i64::from(index.length)).contains(&source_index) {
                        break;
                    }
                    let Some(value) = self.row_integer(variable, &[source, source_index]) else {
                        break;
                    };
                    value
                }
            };
            let value = match plan.operation {
                Operation::Set => right,
                Operation::Add => current.wrapping_add(right),
                Operation::Sub => current.wrapping_sub(right),
            };
            let indices = vec![destination_owner, destination_index];
            if sparse_destination {
                if completed == 0 {
                    self.invalidate_array_find_cache(plan.destination);
                }
                self.variable_store_mut()
                    .set(plan.destination, indices, Value::Int(value));
            } else {
                self.set_internal_resolved(plan.destination, indices, Value::Int(value));
            }
            counter = counter.wrapping_add(step);
            if !coalesce_counter {
                self.write_integer_slot(plan.counter, counter);
            }
            completed += 1;
        }
        if completed == 0 {
            return false;
        }
        if coalesce_counter {
            self.write_integer_slot(plan.counter, counter);
        }
        for index in pc + 1..pc + LOOP_COST {
            if let Some(id) = self.instruction_builtins[index as usize] {
                self.record_builtin(u32::from(id.get() - 1));
            }
        }
        let charged = (u64::from(completed) * u64::from(LOOP_COST) - 1) as u32;
        *remaining -= charged;
        self.pc = pc;
        true
    }
}
