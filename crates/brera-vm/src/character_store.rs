use std::collections::HashMap;

use brera_core::{VariableId, VariableLayout};

use crate::store::{SparseDefaults, SparseVariables};

pub(crate) fn copy(
    layouts: &[VariableLayout],
    values: &mut SparseVariables,
    source: u32,
    destination: u32,
) {
    let source = i64::from(source);
    let destination = i64::from(destination);
    for variable in character_variables(layouts, values) {
        values.index_characters(variable);
        let copied = values
            .character(variable, source)
            .map(|(indices, value)| {
                let mut indices = indices.to_vec();
                indices[0] = destination;
                (indices, value.clone())
            })
            .collect::<Vec<_>>();
        values.remove_character(variable, destination);
        for (indices, value) in copied {
            values.insert(variable, indices, value);
        }
    }
}

pub(crate) fn copy_defaults(
    layouts: &[VariableLayout],
    values: &mut SparseDefaults,
    source: u32,
    destination: u32,
) {
    let source = i64::from(source);
    let destination = i64::from(destination);
    let entries = values
        .iter()
        .filter(|(variable, prefix, _, _)| {
            is_character(layouts, *variable) && *prefix == Some(source)
        })
        .map(|(variable, _, dimensions, value)| {
            let indices = vec![destination];
            (variable, indices, dimensions.to_vec(), value.clone())
        })
        .collect::<Vec<_>>();
    for (variable, layout) in layouts.iter().enumerate() {
        if layout.character {
            values.remove_scope(variable as VariableId, Some(destination));
        }
    }
    for (variable, indices, dimensions, value) in entries {
        values.insert(variable, indices, dimensions, value);
    }
}

pub(crate) fn delete(layouts: &[VariableLayout], values: &mut SparseVariables, slots: &[u32]) {
    for variable in character_variables(layouts, values) {
        let entries = values.remove_variable(variable);
        let mut retained =
            foldhash::HashMap::with_capacity_and_hasher(entries.len(), Default::default());
        for (mut indices, value) in entries {
            let Some(slot) = indices.first_mut() else {
                continue;
            };
            let Ok(slot_u32) = u32::try_from(*slot) else {
                continue;
            };
            if slots.binary_search(&slot_u32).is_ok() {
                continue;
            }
            *slot -= slots.partition_point(|deleted| *deleted < slot_u32) as i64;
            retained.insert(indices, value);
        }
        values.replace_variable(variable, retained);
        values.index_characters(variable);
    }
}

pub(crate) fn delete_defaults(
    layouts: &[VariableLayout],
    values: &mut SparseDefaults,
    slots: &[u32],
) {
    let entries = values
        .iter()
        .filter_map(|(variable, indices, dimensions, value)| {
            if !is_character(layouts, variable) {
                return Some((
                    variable,
                    indices.into_iter().collect(),
                    dimensions.to_vec(),
                    value.clone(),
                ));
            }
            let slot = u32::try_from(indices?).ok()?;
            if slots.binary_search(&slot).is_ok() {
                return None;
            }
            let indices = vec![indices? - slots.partition_point(|deleted| *deleted < slot) as i64];
            Some((variable, indices, dimensions.to_vec(), value.clone()))
        })
        .collect::<Vec<_>>();
    *values = entries.into_iter().collect();
}

pub(crate) fn clear(layouts: &[VariableLayout], values: &mut SparseVariables) {
    values.retain_variables(|variable| !is_character(layouts, variable));
}

pub(crate) fn clear_defaults(layouts: &[VariableLayout], values: &mut SparseDefaults) {
    let entries = values
        .iter()
        .filter(|(variable, _, _, _)| !is_character(layouts, *variable))
        .map(|(variable, indices, dimensions, value)| {
            (
                variable,
                indices.into_iter().collect(),
                dimensions.to_vec(),
                value.clone(),
            )
        })
        .collect::<Vec<_>>();
    *values = entries.into_iter().collect();
}

pub(crate) fn retain(layouts: &[VariableLayout], values: &mut SparseVariables, slots: &[u32]) {
    let positions = slots
        .iter()
        .enumerate()
        .map(|(position, slot)| (*slot, position as i64))
        .collect::<HashMap<_, _>>();
    for variable in character_variables(layouts, values) {
        let entries = values.remove_variable(variable);
        let mut retained =
            foldhash::HashMap::with_capacity_and_hasher(entries.len(), Default::default());
        for (mut indices, value) in entries {
            let Some(slot) = indices.first_mut() else {
                continue;
            };
            let Some(position) = u32::try_from(*slot)
                .ok()
                .and_then(|slot| positions.get(&slot))
            else {
                continue;
            };
            *slot = *position;
            retained.insert(indices, value);
        }
        values.replace_variable(variable, retained);
        values.index_characters(variable);
    }
}

pub(crate) fn retain_defaults(
    layouts: &[VariableLayout],
    values: &mut SparseDefaults,
    slots: &[u32],
) {
    let positions = slots
        .iter()
        .enumerate()
        .map(|(position, slot)| (*slot, position as i64))
        .collect::<HashMap<_, _>>();
    let entries = values
        .iter()
        .filter_map(|(variable, indices, dimensions, value)| {
            if !is_character(layouts, variable) {
                return Some((variable, Vec::new(), dimensions.to_vec(), value.clone()));
            }
            let slot = u32::try_from(indices?).ok()?;
            let position = *positions.get(&slot)?;
            Some((variable, vec![position], dimensions.to_vec(), value.clone()))
        })
        .collect::<Vec<_>>();
    *values = entries.into_iter().collect();
}

pub(crate) fn swap(
    layouts: &[VariableLayout],
    values: &mut SparseVariables,
    left: u32,
    right: u32,
) {
    if left == right {
        return;
    }
    let left = i64::from(left);
    let right = i64::from(right);
    for variable in character_variables(layouts, values) {
        values.index_characters(variable);
        let mut swapped = Vec::new();
        for slot in [left, right] {
            swapped.extend(values.character(variable, slot).map(|(indices, value)| {
                let mut indices = indices.to_vec();
                indices[0] = if slot == left { right } else { left };
                (indices, value.clone())
            }));
        }
        values.remove_character(variable, left);
        values.remove_character(variable, right);
        for (indices, value) in swapped {
            values.insert(variable, indices, value);
        }
    }
}

pub(crate) fn swap_defaults(
    layouts: &[VariableLayout],
    values: &mut SparseDefaults,
    left: u32,
    right: u32,
) {
    if left == right {
        return;
    }
    let left = i64::from(left);
    let right = i64::from(right);
    for (variable, layout) in layouts.iter().enumerate() {
        if layout.character {
            values.swap_scopes(variable as VariableId, left, right);
        }
    }
}

fn character_variables(layouts: &[VariableLayout], values: &SparseVariables) -> Vec<VariableId> {
    values
        .variable_ids()
        .filter(|variable| is_character(layouts, *variable))
        .collect()
}

fn is_character(layouts: &[VariableLayout], variable: VariableId) -> bool {
    layouts
        .get(variable as usize)
        .is_some_and(|layout| layout.character)
}

#[cfg(test)]
mod tests {
    use crate::Value;

    use super::*;

    fn layouts() -> Vec<VariableLayout> {
        vec![
            VariableLayout {
                character: true,
                ..VariableLayout::default()
            },
            VariableLayout::default(),
        ]
    }

    fn values(entries: &[(VariableId, i64, i64)]) -> SparseVariables {
        entries
            .iter()
            .map(|(variable, slot, value)| ((*variable, vec![*slot]), Value::Int(*value)))
            .collect()
    }

    #[test]
    fn copies_and_replaces_a_character_slot() {
        let layouts = layouts();
        let mut values = values(&[(0, 0, 10), (0, 1, 20), (1, 1, 30)]);
        copy(&layouts, &mut values, 0, 1);

        assert_eq!(values.get(0, &[1]), Some(&Value::Int(10)));
        assert_eq!(values.get(1, &[1]), Some(&Value::Int(30)));
    }

    #[test]
    fn copying_same_or_empty_slot_preserves_other_slots() {
        let mut values = values(&[(0, 0, 10), (0, 1, 20), (0, 2, 30)]);
        copy(&layouts(), &mut values, 0, 0);
        assert_eq!(values.get(0, &[0]), Some(&Value::Int(10)));
        copy(&layouts(), &mut values, 3, 1);
        assert_eq!(values.get(0, &[1]), None);
        assert_eq!(values.get(0, &[2]), Some(&Value::Int(30)));
    }

    #[test]
    fn copying_defaults_replaces_all_destination_regions() {
        let layouts = layouts();
        let mut defaults = SparseDefaults::new();
        defaults.insert(0, vec![0], vec![2], Value::Int(7));
        defaults.insert(0, vec![1], vec![4], Value::Int(9));
        copy_defaults(&layouts, &mut defaults, 0, 1);
        assert_eq!(defaults.get(0, true, &[1, 0]), Some(&Value::Int(7)));
        assert_eq!(defaults.get(0, true, &[1, 3]), None);
        copy_defaults(&layouts, &mut defaults, 2, 1);
        assert_eq!(defaults.get(0, true, &[1, 0]), None);
    }

    #[test]
    fn deletes_and_compacts_character_slots() {
        let layouts = layouts();
        let mut values = values(&[(0, 0, 10), (0, 1, 20), (0, 2, 30), (1, 2, 40)]);
        delete(&layouts, &mut values, &[1]);

        assert_eq!(values.get(0, &[0]), Some(&Value::Int(10)));
        assert_eq!(values.get(0, &[1]), Some(&Value::Int(30)));
        assert_eq!(values.get(1, &[2]), Some(&Value::Int(40)));
    }

    #[test]
    fn swaps_and_clears_only_character_variables() {
        let layouts = layouts();
        let mut values = values(&[(0, 0, 10), (0, 1, 20), (1, 0, 30)]);
        swap(&layouts, &mut values, 0, 1);

        assert_eq!(values.get(0, &[0]), Some(&Value::Int(20)));
        assert_eq!(values.get(0, &[1]), Some(&Value::Int(10)));
        clear(&layouts, &mut values);
        assert_eq!(values.len(), 1);
        assert_eq!(values.get(1, &[0]), Some(&Value::Int(30)));
    }

    #[test]
    fn swapping_reindexes_only_the_selected_character_values() {
        let mut values = SparseVariables::new();
        values.insert(0, vec![0, 0], Value::Int(10));
        values.insert(0, vec![0, 1], Value::Int(11));
        values.insert(0, vec![2, 0], Value::Int(30));
        values.index_characters(0);
        swap(&layouts(), &mut values, 0, 1);
        assert_eq!(values.get(0, &[0, 0]), None);
        assert_eq!(values.get(0, &[1, 0]), Some(&Value::Int(10)));
        assert_eq!(values.get(0, &[1, 1]), Some(&Value::Int(11)));
        assert_eq!(values.get(0, &[2, 0]), Some(&Value::Int(30)));
        assert_eq!(values.character(0, 0).count(), 0);
        assert_eq!(values.character(0, 1).count(), 2);
        assert_eq!(values.character(0, 2).count(), 1);
        assert_eq!(values.len(), 3);
    }

    #[test]
    fn swapping_defaults_preserves_unrelated_scopes_and_range_order() {
        let mut defaults = SparseDefaults::new();
        defaults.insert(0, vec![0], vec![4], Value::Int(7));
        defaults.insert(0, vec![0], vec![2], Value::Int(8));
        defaults.insert(0, vec![2], vec![4], Value::Int(9));
        defaults.insert(1, vec![], vec![4], Value::Int(5));
        swap_defaults(&layouts(), &mut defaults, 0, 1);
        assert_eq!(defaults.get(0, true, &[0, 0]), None);
        assert_eq!(defaults.get(0, true, &[1, 0]), Some(&Value::Int(8)));
        assert_eq!(defaults.get(0, true, &[1, 3]), Some(&Value::Int(7)));
        assert_eq!(defaults.get(0, true, &[2, 0]), Some(&Value::Int(9)));
        assert_eq!(defaults.get(1, false, &[0]), Some(&Value::Int(5)));
    }

    #[test]
    fn retains_character_slots_in_requested_order() {
        let layouts = layouts();
        let mut values = values(&[(0, 0, 10), (0, 1, 20), (0, 2, 30), (1, 2, 40)]);
        retain(&layouts, &mut values, &[2, 0]);

        assert_eq!(values.get(0, &[0]), Some(&Value::Int(30)));
        assert_eq!(values.get(0, &[1]), Some(&Value::Int(10)));
        assert_eq!(values.get(0, &[2]), None);
        assert_eq!(values.get(1, &[2]), Some(&Value::Int(40)));
    }
}
