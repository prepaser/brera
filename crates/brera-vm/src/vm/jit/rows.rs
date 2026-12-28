use super::*;
use crate::store::VariableStore;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum RowKind {
    Integer,
    Empty,
}

fn encode(value: &Value, kind: RowKind) -> Option<i64> {
    match (kind, value) {
        (RowKind::Integer, Value::Int(value)) => Some(*value),
        (RowKind::Empty, Value::Text(value)) => Some(i64::from(value.as_str()?.is_empty())),
        _ => None,
    }
}

pub(super) fn available(
    vm: &Vm,
    id: VariableId,
    owner: Option<i64>,
    start: i64,
) -> Option<(usize, usize)> {
    let layout = vm.program.variable_layouts.get(id as usize)?;
    let &[length] = layout.dimensions.as_slice() else {
        return None;
    };
    if layout.character != owner.is_some()
        || owner.is_some_and(|owner| owner < 0 || owner >= i64::from(vm.data.character_count))
    {
        return None;
    }
    let first = usize::try_from(start).ok()?;
    let length = usize::try_from(length).ok()?;
    (first < length).then_some((first, length))
}

pub(super) fn direct(
    vm: &Vm,
    id: VariableId,
    owner: Option<i64>,
    start: i64,
    len: usize,
    reverse: bool,
) -> Option<(i64, i64)> {
    if owner.is_some() {
        return None;
    }
    let (first, length) = available(vm, id, owner, start)?;
    let end = first.checked_add(len)?;
    if end > length {
        return None;
    }
    let values = vm
        .data
        .dense_variables
        .get(id as usize)?
        .as_ref()?
        .get(first..end)?;
    if !values.iter().all(|value| matches!(value, Value::Int(_))) {
        return None;
    }
    let Value::Int(value) = (if reverse {
        values.last()?
    } else {
        values.first()?
    }) else {
        return None;
    };
    let address = value as *const i64 as usize as i64;
    let stride = std::mem::size_of::<Value>() as i64;
    Some((address, if reverse { -stride } else { stride }))
}

pub(super) fn gather(
    vm: &Vm,
    id: VariableId,
    owner: Option<i64>,
    start: i64,
    output: &mut [i64],
    kind: RowKind,
) -> Option<()> {
    let (first, length) = available(vm, id, owner, start)?;
    let end = first.checked_add(output.len())?;
    if end > length {
        return None;
    }

    if owner.is_none()
        && let Some(Some(values)) = vm.data.dense_variables.get(id as usize)
    {
        for (slot, value) in output.iter_mut().zip(values.get(first..end)?) {
            *slot = encode(value, kind)?;
        }
        return Some(());
    }

    let store = VariableStore::new(
        &vm.program.variable_layouts,
        &vm.data.variables,
        &vm.data.dense_variables,
        &vm.data.indexed_variables,
        &vm.data.sparse_defaults,
    );
    let mut indices = [owner.unwrap_or_default(), start];
    let offset = usize::from(owner.is_none());
    for slot in output {
        *slot = encode(store.get(id, &indices[offset..]), kind)?;
        indices[1] = indices[1].wrapping_add(1);
    }
    Some(())
}
