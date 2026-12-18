use super::*;

pub(super) fn finish_add_characters(
    vm: &mut Vm,
    values: Vec<Value>,
    expressions: Vec<ExprCode>,
    next: usize,
    special: bool,
    span: Span,
) -> Option<VmEvent> {
    let Some(csv_no) = values.first().map(Value::as_int) else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "ADDCHARA continuation requires one character number",
            span,
        ));
    };
    if let Err(event) = vm.add_character(csv_no, special, span) {
        return Some(event);
    }
    let expression = expressions.get(next).cloned()?;
    vm.start_values_expression(
        vec![expression],
        ExpressionContinuation::AddCharacters {
            expressions,
            next: next + 1,
            special,
        },
        span,
    )
}

pub(super) fn finish_add_copy_characters(
    vm: &mut Vm,
    values: Vec<Value>,
    expressions: Vec<ExprCode>,
    next: usize,
    span: Span,
) -> Option<VmEvent> {
    let Some(source) = values.first().map(Value::as_int) else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "ADDCOPYCHARA continuation requires one character index",
            span,
        ));
    };
    if let Err(event) = vm.append_character_copy(source, span) {
        return Some(event);
    }
    let expression = expressions.get(next).cloned()?;
    vm.start_values_expression(
        vec![expression],
        ExpressionContinuation::AddCopyCharacters {
            expressions,
            next: next + 1,
        },
        span,
    )
}

pub(super) fn finish_character_operation(
    vm: &mut Vm,
    values: Vec<Value>,
    operation: CharacterOperation,
    span: Span,
) -> Option<VmEvent> {
    let arguments = values.iter().map(Value::as_int).collect::<Vec<_>>();
    let pair = || {
        arguments
            .first()
            .copied()
            .zip(arguments.get(1).copied())
            .ok_or_else(|| {
                vm.fault(
                    "E_EXPR_STATE",
                    "character operation requires two indices",
                    span,
                )
            })
    };
    let result = match operation {
        CharacterOperation::AddVoid => vm.ensure_character_capacity(1, span).map(|()| {
            vm.initialize_character_defaults(vm.data.character_count);
            vm.data.character_count += 1;
        }),
        CharacterOperation::AddCopy => unreachable!(),
        CharacterOperation::Copy => {
            pair().and_then(|(source, destination)| vm.copy_character(source, destination, span))
        }
        CharacterOperation::Delete => vm.delete_characters(arguments, span),
        CharacterOperation::DeleteAll => {
            vm.clear_characters();
            Ok(())
        }
        CharacterOperation::Swap => {
            pair().and_then(|(left, right)| vm.swap_characters(left, right, span))
        }
    };
    result.err()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_pickup_characters(
    vm: &mut Vm,
    values: Vec<Value>,
    expressions: Vec<ExprCode>,
    allow_negative: Vec<bool>,
    next: usize,
    mut slots: Vec<u32>,
    initial_count: u32,
    span: Span,
) -> Option<VmEvent> {
    let Some(slot) = values.first().map(Value::as_int) else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "PICKUPCHARA continuation requires one character index",
            span,
        ));
    };
    let current = next.saturating_sub(1);
    if !(slot < 0 && allow_negative.get(current).copied().unwrap_or(false)) {
        let Ok(slot_index) = u32::try_from(slot) else {
            return Some(vm.fault(
                "E_CHARACTER_RANGE",
                &format!("character slot {slot} is out of range"),
                span,
            ));
        };
        if slot_index >= initial_count {
            return Some(vm.fault(
                "E_CHARACTER_RANGE",
                &format!("character slot {slot} is out of range"),
                span,
            ));
        }
        if !slots.contains(&slot_index) {
            slots.push(slot_index);
        }
    }
    if let Some(expression) = expressions.get(next).cloned() {
        vm.start_values_expression(
            vec![expression],
            ExpressionContinuation::PickupCharacters {
                expressions,
                allow_negative,
                next: next + 1,
                slots,
                initial_count,
            },
            span,
        )
    } else {
        for (index, &slot) in slots.iter().enumerate() {
            if index != slot as usize
                && (index >= vm.data.character_count as usize || slot >= vm.data.character_count)
            {
                return Some(vm.fault("E_CHARACTER_RANGE", "character slot is out of range", span));
            }
        }
        vm.pickup_characters(&slots);
        None
    }
}

pub(super) fn finish_sort_characters(
    vm: &mut Vm,
    values: Vec<Value>,
    variable: VariableId,
    descending: bool,
    span: Span,
) -> Option<VmEvent> {
    let (variable, indices) = match vm.evaluate_target_indices(variable, &values, span) {
        Ok(target) => target,
        Err(event) => return Some(event),
    };
    vm.sort_characters(variable, &indices, descending, span)
        .err()
}

pub(super) fn finish_parameter_update(
    vm: &mut Vm,
    values: Vec<Value>,
    span: Span,
) -> Option<VmEvent> {
    let Some(character) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "CUPCHECK continuation requires one character index",
            span,
        ));
    };
    vm.update_parameters(character.as_int(), true, span).err()
}
