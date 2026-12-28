use brera_core::{ValueType, VariableId, VariableLayout};
use foldhash::{HashMap, HashSet};
use smallvec::SmallVec;

use crate::Value;

#[derive(Clone, Debug, Default)]
pub(crate) struct SparseVariables {
    values: VariablePages,
    first_indices: HashMap<VariableId, HashMap<i64, HashSet<Vec<i64>>>>,
    len: usize,
}

const VARIABLE_PAGE_SIZE: usize = 256;

type SparseValues = HashMap<Vec<i64>, Value>;
type VariablePage = [Option<Box<VariableEntries>>; VARIABLE_PAGE_SIZE];

#[derive(Clone, Debug)]
struct VariableEntries {
    active_index: usize,
    values: SparseValues,
}

#[derive(Clone, Debug, Default)]
struct VariablePages {
    pages: Vec<Option<Box<VariablePage>>>,
    overflow: HashMap<VariableId, Box<VariableEntries>>,
    active: Vec<VariableId>,
}

impl VariablePages {
    fn location(id: VariableId) -> Option<(usize, usize)> {
        let id = id as usize;
        (id < brera_core::MAX_COMPILE_VARIABLES)
            .then_some((id / VARIABLE_PAGE_SIZE, id % VARIABLE_PAGE_SIZE))
    }

    fn entry(&self, id: VariableId) -> Option<&VariableEntries> {
        if let Some((page, slot)) = Self::location(id) {
            self.pages.get(page)?.as_ref()?.get(slot)?.as_deref()
        } else {
            self.overflow.get(&id).map(Box::as_ref)
        }
    }

    fn entry_mut(&mut self, id: VariableId) -> Option<&mut VariableEntries> {
        if let Some((page, slot)) = Self::location(id) {
            self.pages
                .get_mut(page)?
                .as_mut()?
                .get_mut(slot)?
                .as_deref_mut()
        } else {
            self.overflow.get_mut(&id).map(Box::as_mut)
        }
    }

    fn get(&self, id: &VariableId) -> Option<&SparseValues> {
        self.entry(*id).map(|entry| &entry.values)
    }

    fn get_mut(&mut self, id: &VariableId) -> Option<&mut SparseValues> {
        self.entry_mut(*id).map(|entry| &mut entry.values)
    }

    fn contains_key(&self, id: &VariableId) -> bool {
        self.entry(*id).is_some()
    }

    fn get_or_insert(&mut self, id: VariableId) -> &mut SparseValues {
        if !self.contains_key(&id) {
            self.insert(id, HashMap::default());
        }
        self.get_mut(&id).expect("variable entry exists")
    }

    fn insert(&mut self, id: VariableId, values: SparseValues) {
        if let Some(entry) = self.entry_mut(id) {
            entry.values = values;
            return;
        }
        let entry = Box::new(VariableEntries {
            active_index: self.active.len(),
            values,
        });
        self.active.push(id);
        if let Some((page, slot)) = Self::location(id) {
            if self.pages.len() <= page {
                self.pages.resize_with(page + 1, || None);
            }
            let page =
                self.pages[page].get_or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
            page[slot] = Some(entry);
        } else {
            self.overflow.insert(id, entry);
        }
    }

    fn remove(&mut self, id: &VariableId) -> Option<SparseValues> {
        let entry = if let Some((page, slot)) = Self::location(*id) {
            self.pages.get_mut(page)?.as_mut()?.get_mut(slot)?.take()?
        } else {
            self.overflow.remove(id)?
        };
        self.active.swap_remove(entry.active_index);
        if let Some(&moved) = self.active.get(entry.active_index) {
            self.entry_mut(moved)
                .expect("active variable entry exists")
                .active_index = entry.active_index;
        }
        Some(entry.values)
    }

    fn reserve(&mut self, additional: usize) {
        self.active.reserve(additional);
    }

    fn keys(&self) -> impl Iterator<Item = &VariableId> {
        self.active.iter()
    }

    fn iter(&self) -> impl Iterator<Item = (&VariableId, &SparseValues)> {
        self.active
            .iter()
            .map(|id| (id, self.get(id).expect("active variable entry exists")))
    }

    fn retain(&mut self, mut keep: impl FnMut(&VariableId, &mut SparseValues) -> bool) {
        let mut index = 0;
        while let Some(&id) = self.active.get(index) {
            if keep(
                &id,
                self.get_mut(&id).expect("active variable entry exists"),
            ) {
                index += 1;
            } else {
                self.remove(&id);
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SparseDefaults {
    values: HashMap<(VariableId, Option<i64>), DefaultRegions>,
}

type DefaultRegions = Vec<(Vec<u32>, Value)>;

impl SparseDefaults {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub(crate) fn get(
        &self,
        variable: VariableId,
        character: bool,
        indices: &[i64],
    ) -> Option<&Value> {
        let prefix = character.then(|| indices.first().copied()).flatten();
        let dimensions = self.values.get(&(variable, prefix))?;
        dimensions.iter().rev().find_map(|(dimensions, value)| {
            (indices.len() >= usize::from(character)
                && indices[usize::from(character)..]
                    .iter()
                    .zip(dimensions)
                    .all(|(index, dimension)| *index >= 0 && *index < i64::from(*dimension)))
            .then_some(value)
        })
    }

    pub(crate) fn insert(
        &mut self,
        variable: VariableId,
        prefix: Vec<i64>,
        dimensions: Vec<u32>,
        value: Value,
    ) -> Option<Value> {
        let prefix = prefix.first().copied().filter(|_| !prefix.is_empty());
        let entries = self.values.entry((variable, prefix)).or_default();
        let previous = entries
            .iter()
            .position(|(saved, _)| *saved == dimensions)
            .map(|position| entries.remove(position).1);
        entries.push((dimensions, value));
        previous
    }

    pub(crate) fn take_variable(
        &mut self,
        variable: VariableId,
    ) -> Vec<(Vec<i64>, Vec<u32>, Value)> {
        let mut defaults = Vec::new();
        self.values.retain(|(id, character), entries| {
            if *id != variable {
                return true;
            }
            for (dimensions, value) in entries.drain(..) {
                defaults.push((character.iter().copied().collect(), dimensions, value));
            }
            false
        });
        defaults
    }

    pub(crate) fn remove_variable(&mut self, variable: VariableId) {
        self.values.retain(|(id, _), _| *id != variable);
    }

    pub(crate) fn remove_scope(&mut self, variable: VariableId, prefix: Option<i64>) {
        self.values.remove(&(variable, prefix));
    }

    pub(crate) fn swap_scopes(&mut self, variable: VariableId, left: i64, right: i64) {
        let left_entries = self.values.remove(&(variable, Some(left)));
        let right_entries = self.values.remove(&(variable, Some(right)));
        if let Some(entries) = left_entries {
            self.values.insert((variable, Some(right)), entries);
        }
        if let Some(entries) = right_entries {
            self.values.insert((variable, Some(left)), entries);
        }
    }

    pub(crate) fn scope(
        &self,
        variable: VariableId,
        prefix: Option<i64>,
    ) -> impl Iterator<Item = (&[u32], &Value)> {
        self.values
            .get(&(variable, prefix))
            .into_iter()
            .flatten()
            .map(|(dimensions, value)| (dimensions.as_slice(), value))
    }

    pub(crate) fn iter(
        &self,
    ) -> impl Iterator<Item = (VariableId, Option<i64>, &[u32], &Value)> + '_ {
        self.values.iter().flat_map(|((variable, prefix), values)| {
            values
                .iter()
                .map(move |(dimensions, value)| (*variable, *prefix, dimensions.as_slice(), value))
        })
    }
}

impl FromIterator<(VariableId, Vec<i64>, Vec<u32>, Value)> for SparseDefaults {
    fn from_iter<T: IntoIterator<Item = (VariableId, Vec<i64>, Vec<u32>, Value)>>(iter: T) -> Self {
        let mut defaults = Self::new();
        for (variable, prefix, dimensions, value) in iter {
            defaults.insert(variable, prefix.into_iter().collect(), dimensions, value);
        }
        defaults
    }
}

impl SparseVariables {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[cfg(test)]
    pub(crate) fn characters_indexed(&self, variable: VariableId) -> bool {
        self.first_indices.contains_key(&variable)
    }

    pub(crate) fn reserve(&mut self, additional: usize) {
        self.values.reserve(additional.min(64));
    }

    pub(crate) fn get(&self, variable: VariableId, indices: &[i64]) -> Option<&Value> {
        self.values.get(&variable)?.get(indices)
    }

    pub(crate) fn insert(
        &mut self,
        variable: VariableId,
        indices: Vec<i64>,
        value: Value,
    ) -> Option<Value> {
        match self.values.get_or_insert(variable).entry(indices) {
            std::collections::hash_map::Entry::Occupied(mut entry) => Some(entry.insert(value)),
            std::collections::hash_map::Entry::Vacant(entry) => {
                if let Some(groups) = self.first_indices.get_mut(&variable)
                    && let Some(&first) = entry.key().first()
                {
                    groups.entry(first).or_default().insert(entry.key().clone());
                }
                entry.insert(value);
                self.len += 1;
                None
            }
        }
    }

    pub(crate) fn remove(&mut self, variable: VariableId, indices: &[i64]) -> Option<Value> {
        let values = self.values.get_mut(&variable)?;
        let removed = values.remove(indices);
        if removed.is_some() {
            self.len -= 1;
            if let Some(&first) = indices.first()
                && let Some(groups) = self.first_indices.get_mut(&variable)
                && let Some(keys) = groups.get_mut(&first)
            {
                keys.remove(indices);
                if keys.is_empty() {
                    groups.remove(&first);
                }
            }
        }
        if values.is_empty() {
            self.values.remove(&variable);
        }
        removed
    }

    pub(crate) fn remove_variable(&mut self, variable: VariableId) -> HashMap<Vec<i64>, Value> {
        let values = self.values.remove(&variable).unwrap_or_default();
        self.first_indices.remove(&variable);
        self.len -= values.len();
        values
    }

    pub(crate) fn remove_character(&mut self, variable: VariableId, character: i64) {
        if let Some(groups) = self.first_indices.get_mut(&variable) {
            if let Some(keys) = groups.remove(&character) {
                let values = self.values.get_mut(&variable).unwrap();
                for key in keys {
                    values.remove(&key);
                    self.len -= 1;
                }
                if values.is_empty() {
                    self.values.remove(&variable);
                }
            }
        } else if let Some(values) = self.values.get_mut(&variable) {
            let previous = values.len();
            values.retain(|indices, _| indices.first().copied() != Some(character));
            self.len -= previous - values.len();
            if values.is_empty() {
                self.values.remove(&variable);
            }
        }
    }

    pub(crate) fn remove_character_range(
        &mut self,
        variable: VariableId,
        character: i64,
        range: Option<std::ops::Range<i64>>,
    ) {
        if range.as_ref().is_some_and(std::ops::Range::is_empty) {
            return;
        }
        self.index_characters(variable);
        let Some(range) = range else {
            self.remove_character(variable, character);
            return;
        };
        let keys = self.first_indices[&variable]
            .get(&character)
            .into_iter()
            .flatten()
            .filter(|indices| indices.get(1).is_some_and(|index| range.contains(index)))
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            self.remove(variable, &key);
        }
    }

    pub(crate) fn index_characters(&mut self, variable: VariableId) {
        self.first_indices.entry(variable).or_insert_with(|| {
            let mut groups: HashMap<i64, HashSet<Vec<i64>>> = HashMap::default();
            if let Some(values) = self.values.get(&variable) {
                for indices in values.keys() {
                    if let Some(&first) = indices.first() {
                        groups.entry(first).or_default().insert(indices.clone());
                    }
                }
            }
            groups
        });
    }

    pub(crate) fn character(
        &self,
        variable: VariableId,
        character: i64,
    ) -> impl Iterator<Item = (&[i64], &Value)> {
        let groups = self.first_indices.get(&variable);
        let indexed = groups
            .and_then(|groups| groups.get(&character))
            .into_iter()
            .flatten()
            .map(move |indices| {
                (
                    indices.as_slice(),
                    &self.values.get(&variable).expect("indexed variable exists")[indices],
                )
            });
        let unindexed = self
            .values
            .get(&variable)
            .filter(|_| groups.is_none())
            .into_iter()
            .flat_map(move |values| {
                values.iter().filter_map(move |(indices, value)| {
                    (indices.first() == Some(&character)).then_some((indices.as_slice(), value))
                })
            });
        indexed.chain(unindexed)
    }

    pub(crate) fn remove_region(
        &mut self,
        variable: VariableId,
        prefix: &[i64],
        dimensions: &[u32],
    ) {
        let in_region = |indices: &[i64]| {
            let in_prefix = indices.len() >= prefix.len()
                && indices
                    .iter()
                    .zip(prefix)
                    .all(|(index, expected)| index == expected);
            let in_dimensions = indices.get(prefix.len()..).is_some_and(|indices| {
                indices.len() >= dimensions.len()
                    && indices
                        .iter()
                        .zip(dimensions)
                        .all(|(index, dimension)| *index >= 0 && *index < i64::from(*dimension))
            });
            in_prefix && in_dimensions
        };
        if self.first_indices.contains_key(&variable) {
            let keys = self
                .values
                .get(&variable)
                .into_iter()
                .flat_map(|values| values.keys())
                .filter(|indices| in_region(indices))
                .cloned()
                .collect::<Vec<_>>();
            for key in keys {
                self.remove(variable, &key);
            }
        } else if let Some(values) = self.values.get_mut(&variable) {
            let previous = values.len();
            values.retain(|indices, _| !in_region(indices));
            self.len -= previous - values.len();
            if values.is_empty() {
                self.values.remove(&variable);
            }
        }
    }

    pub(crate) fn replace_variable(
        &mut self,
        variable: VariableId,
        values: HashMap<Vec<i64>, Value>,
    ) {
        self.remove_variable(variable);
        self.len += values.len();
        if !values.is_empty() {
            self.values.insert(variable, values);
        }
    }

    pub(crate) fn variable(&self, variable: VariableId) -> Option<&HashMap<Vec<i64>, Value>> {
        self.values.get(&variable)
    }

    pub(crate) fn variable_ids(&self) -> impl Iterator<Item = VariableId> + '_ {
        self.values.keys().copied()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (VariableId, &[i64], &Value)> + '_ {
        self.values.iter().flat_map(|(&variable, values)| {
            values
                .iter()
                .map(move |(indices, value)| (variable, indices.as_slice(), value))
        })
    }

    pub(crate) fn retain_variables(&mut self, mut keep: impl FnMut(VariableId) -> bool) {
        self.values.retain(|&variable, values| {
            if keep(variable) {
                true
            } else {
                self.len -= values.len();
                false
            }
        });
        self.first_indices
            .retain(|variable, _| self.values.contains_key(variable));
    }
}

impl FromIterator<((VariableId, Vec<i64>), Value)> for SparseVariables {
    fn from_iter<T: IntoIterator<Item = ((VariableId, Vec<i64>), Value)>>(iter: T) -> Self {
        let mut values = Self::new();
        for ((variable, indices), value) in iter {
            values.insert(variable, indices, value);
        }
        values
    }
}

impl<const N: usize> From<[((VariableId, Vec<i64>), Value); N]> for SparseVariables {
    fn from(entries: [((VariableId, Vec<i64>), Value); N]) -> Self {
        entries.into_iter().collect()
    }
}

static DEFAULT_INTEGER: Value = Value::Int(0);
static DEFAULT_STRING: Value = Value::Text(brera_core::EraString::Utf8(String::new()));

pub(crate) struct VariableStore<'a> {
    layouts: &'a [VariableLayout],
    scalars: &'a [Value],
    dense: &'a [Option<Vec<Value>>],
    sparse: &'a SparseVariables,
    sparse_defaults: &'a SparseDefaults,
}

impl<'a> VariableStore<'a> {
    pub(crate) fn new(
        layouts: &'a [VariableLayout],
        scalars: &'a [Value],
        dense: &'a [Option<Vec<Value>>],
        sparse: &'a SparseVariables,
        sparse_defaults: &'a SparseDefaults,
    ) -> Self {
        Self {
            layouts,
            scalars,
            dense,
            sparse,
            sparse_defaults,
        }
    }

    pub(crate) fn get(&self, id: VariableId, indices: &[i64]) -> &'a Value {
        let Some(layout) = self.layouts.get(id as usize) else {
            return &Value::Empty;
        };
        let default = || {
            if !self.sparse_defaults.is_empty()
                && let Some(value) = self.sparse_defaults.get(id, layout.character, indices)
            {
                return value;
            }
            self.scalars
                .get(id as usize)
                .filter(|value| match layout.value_type {
                    ValueType::Integer => matches!(value, Value::Int(_)),
                    ValueType::String => matches!(value, Value::Text(_)),
                })
                .unwrap_or(match layout.value_type {
                    ValueType::Integer => &DEFAULT_INTEGER,
                    ValueType::String => &DEFAULT_STRING,
                })
        };
        if let Some(Some(values)) = self.dense.get(id as usize) {
            return flatten_index(&layout.dimensions, indices)
                .and_then(|index| values.get(index))
                .unwrap_or_else(default);
        }
        if indices.is_empty() && layout.dimensions.is_empty() {
            self.scalars.get(id as usize).unwrap_or_else(default)
        } else if layout.character || layout.dimensions.is_empty() {
            self.sparse.get(id, indices).unwrap_or_else(default)
        } else if indices.len() >= layout.dimensions.len() {
            self.sparse
                .get(id, &indices[..layout.dimensions.len()])
                .unwrap_or_else(default)
        } else {
            let mut indices = SmallVec::<[i64; 4]>::from_slice(indices);
            indices.resize(layout.dimensions.len(), 0);
            self.sparse.get(id, &indices).unwrap_or_else(default)
        }
    }
}

pub(crate) struct VariableStoreMut<'a> {
    layouts: &'a [VariableLayout],
    scalars: &'a mut Vec<Value>,
    dense: &'a mut [Option<Vec<Value>>],
    dense_dirty: &'a mut [Option<Vec<bool>>],
    dense_dirty_indices: &'a mut [Option<Vec<usize>>],
    sparse: &'a mut SparseVariables,
    sparse_variable_ids: &'a mut HashSet<VariableId>,
    sparse_defaults: &'a mut SparseDefaults,
}

impl<'a> VariableStoreMut<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        layouts: &'a [VariableLayout],
        scalars: &'a mut Vec<Value>,
        dense: &'a mut [Option<Vec<Value>>],
        dense_dirty: &'a mut [Option<Vec<bool>>],
        dense_dirty_indices: &'a mut [Option<Vec<usize>>],
        sparse: &'a mut SparseVariables,
        sparse_variable_ids: &'a mut HashSet<VariableId>,
        sparse_defaults: &'a mut SparseDefaults,
    ) -> Self {
        Self {
            layouts,
            scalars,
            dense,
            dense_dirty,
            dense_dirty_indices,
            sparse,
            sparse_variable_ids,
            sparse_defaults,
        }
    }

    pub(crate) fn set_dense(&mut self, id: VariableId, index: usize, value: Value) {
        if let Some(slot) = self
            .dense
            .get_mut(id as usize)
            .and_then(Option::as_mut)
            .and_then(|values| values.get_mut(index))
        {
            *slot = value;
            if let Some(Some(dirty)) = self.dense_dirty.get_mut(id as usize)
                && let Some(flag) = dirty.get_mut(index)
                && !*flag
            {
                *flag = true;
                if let Some(indices) = self
                    .dense_dirty_indices
                    .get_mut(id as usize)
                    .and_then(Option::as_mut)
                {
                    indices.push(index);
                }
            }
        }
    }

    pub(crate) fn set(&mut self, id: VariableId, indices: Vec<i64>, value: Value) {
        if self.dense.get(id as usize).is_some_and(Option::is_some) {
            if let Some(index) = self
                .layouts
                .get(id as usize)
                .and_then(|layout| flatten_index(&layout.dimensions, &indices))
            {
                self.set_dense(id, index, value);
            }
            return;
        }
        let Some(layout) = self.layouts.get(id as usize) else {
            return;
        };
        if indices.is_empty() && layout.dimensions.is_empty() {
            if id as usize >= self.scalars.len() {
                self.scalars.resize(id as usize + 1, Value::Int(0));
            }
            self.scalars[id as usize] = value;
        } else {
            let indices = if layout.character {
                indices
            } else {
                normalized_multi_indices(&layout.dimensions, indices)
            };
            let is_default = if self.sparse_defaults.is_empty() {
                value == default_value(layout)
            } else {
                self.sparse_defaults
                    .get(id, layout.character, &indices)
                    .cloned()
                    .unwrap_or_else(|| default_value(layout))
                    == value
            };
            if is_default {
                self.sparse.remove(id, &indices);
            } else {
                if layout.character {
                    self.sparse.index_characters(id);
                }
                self.sparse.insert(id, indices, value);
                self.sparse_variable_ids.insert(id);
            }
        }
    }
}

fn default_value(layout: &VariableLayout) -> Value {
    match layout.value_type {
        ValueType::Integer => Value::Int(layout.default_int),
        ValueType::String => Value::String(String::new()),
    }
}

pub(crate) fn flatten_index(dimensions: &[u32], indices: &[i64]) -> Option<usize> {
    if indices.len() > dimensions.len() {
        return None;
    }
    let mut flat = 0_usize;
    for (offset, dimension) in dimensions.iter().enumerate() {
        let index = *indices.get(offset).unwrap_or(&0);
        if index < 0 || index >= i64::from(*dimension) {
            return None;
        }
        flat = flat.checked_mul(*dimension as usize)?;
        flat = flat.checked_add(index as usize)?;
    }
    Some(flat)
}

pub(crate) fn unflatten_index(dimensions: &[u32], mut flat: usize) -> Option<Vec<i64>> {
    let length = dimensions.iter().try_fold(1_usize, |length, dimension| {
        length.checked_mul(*dimension as usize)
    })?;
    if flat >= length {
        return None;
    }
    let mut indices = vec![0; dimensions.len()];
    for (index, dimension) in dimensions.iter().enumerate().rev() {
        indices[index] = (flat % *dimension as usize) as i64;
        flat /= *dimension as usize;
    }
    Some(indices)
}

pub(crate) fn normalized_multi_indices(dimensions: &[u32], mut indices: Vec<i64>) -> Vec<i64> {
    if dimensions.is_empty() {
        return indices;
    }
    indices.resize(dimensions.len(), 0);
    indices
}

pub(crate) fn advance_last_index(indices: &mut [i64]) -> bool {
    let Some(index) = indices.last_mut() else {
        return false;
    };
    *index = index.wrapping_add(1);
    true
}

pub(crate) fn array_index(index: i64, length: usize) -> Option<usize> {
    usize::try_from(index).ok().filter(|index| *index < length)
}

pub(crate) fn clamped_array_range(
    start: i64,
    count: Option<i64>,
    length: usize,
) -> Option<(usize, usize)> {
    let start = array_index(start, length)?;
    let count = match count {
        Some(count) => usize::try_from(count).ok()?,
        None => length - start,
    };
    Some((start, start.saturating_add(count).min(length)))
}

pub(crate) fn checked_array_range(
    start: i64,
    count: Option<i64>,
    length: usize,
) -> Option<(usize, usize)> {
    let start = array_index(start, length)?;
    let count = match count {
        Some(count) => usize::try_from(count).ok()?,
        None => length - start,
    };
    Some((start, start.checked_add(count)?)).filter(|(_, end)| *end <= length)
}

pub(crate) fn copy_array_intersection(
    source: &[Value],
    source_dimensions: &[u32],
    destination: &mut [Value],
    destination_dimensions: &[u32],
) -> bool {
    if source_dimensions.len() != destination_dimensions.len() || source_dimensions.is_empty() {
        return false;
    }
    let extents = source_dimensions
        .iter()
        .zip(destination_dimensions)
        .map(|(source, destination)| (*source).min(*destination) as usize)
        .collect::<Vec<_>>();
    if extents.contains(&0) {
        return true;
    }
    let source_strides = array_strides(source_dimensions);
    let destination_strides = array_strides(destination_dimensions);
    let mut indices = vec![0_usize; extents.len()];
    loop {
        let source_index = indices
            .iter()
            .zip(&source_strides)
            .map(|(index, stride)| index * stride)
            .sum::<usize>();
        let destination_index = indices
            .iter()
            .zip(&destination_strides)
            .map(|(index, stride)| index * stride)
            .sum::<usize>();
        let (Some(value), Some(slot)) = (
            source.get(source_index),
            destination.get_mut(destination_index),
        ) else {
            return false;
        };
        slot.clone_from(value);

        let mut dimension = indices.len();
        loop {
            if dimension == 0 {
                return true;
            }
            dimension -= 1;
            indices[dimension] += 1;
            if indices[dimension] < extents[dimension] {
                break;
            }
            indices[dimension] = 0;
        }
    }
}

pub(crate) fn reorder_array_rows(
    values: &mut [Value],
    dimensions: &[u32],
    order: &[usize],
) -> bool {
    let Some((&rows, tail)) = dimensions.split_first() else {
        return false;
    };
    if order.len() > rows as usize || order.iter().any(|index| *index >= rows as usize) {
        return false;
    }
    let Some(row_length) = tail.iter().try_fold(1_usize, |size, dimension| {
        size.checked_mul(*dimension as usize)
    }) else {
        return false;
    };
    if (rows as usize)
        .checked_mul(row_length)
        .is_none_or(|length| values.len() != length)
    {
        return false;
    }
    let original = values.to_vec();
    for (destination, source) in order.iter().copied().enumerate() {
        let source = source * row_length;
        let destination = destination * row_length;
        values[destination..destination + row_length]
            .clone_from_slice(&original[source..source + row_length]);
    }
    true
}

fn array_strides(dimensions: &[u32]) -> Vec<usize> {
    let mut strides = vec![1; dimensions.len()];
    for index in (0..dimensions.len().saturating_sub(1)).rev() {
        strides[index] = strides[index + 1] * dimensions[index + 1] as usize;
    }
    strides
}

#[cfg(test)]
mod tests {
    use brera_core::VariableLayout;

    use super::*;

    #[test]
    fn sparse_variable_pages_track_removal_and_large_ids() {
        let ids = [0, 255, 256, 1_048, 999_999, 1_000_000, u32::MAX];
        let mut values = SparseVariables::new();
        for &id in &ids {
            values.insert(id, vec![1, 2], Value::Int(i64::from(id)));
        }
        for &id in &ids {
            assert_eq!(values.get(id, &[1, 2]), Some(&Value::Int(i64::from(id))));
        }
        assert!(
            values.values.pages.len()
                <= brera_core::MAX_COMPILE_VARIABLES.div_ceil(VARIABLE_PAGE_SIZE)
        );
        assert_eq!(values.values.overflow.len(), 2);
        assert_eq!(values.remove_variable(255).len(), 1);
        assert_eq!(
            values.remove(u32::MAX, &[1, 2]),
            Some(Value::Int(i64::from(u32::MAX)))
        );
        values.index_characters(1_000_000);
        values.remove_character(1_000_000, 1);
        values.replace_variable(256, [(vec![7], Value::Int(9))].into_iter().collect());
        values.retain_variables(|id| id != 1_048);
        let mut actual: Vec<_> = values.variable_ids().collect();
        actual.sort_unstable();
        assert_eq!(actual, [0, 256, 999_999]);
        assert_eq!(values.get(256, &[7]), Some(&Value::Int(9)));
        assert_eq!(values.iter().count(), 3);
    }

    #[test]
    fn character_index_tracks_sparse_mutations() {
        let mut values = SparseVariables::new();
        values.insert(0, vec![1, 0], Value::Int(1));
        values.insert(0, vec![1, 0], Value::Int(2));
        values.insert(0, vec![1, 1], Value::Int(3));
        values.insert(0, vec![2, 0], Value::Int(4));
        values.insert(1, vec![1], Value::Int(5));
        values.index_characters(0);
        values.index_characters(1);
        assert_eq!(values.character(0, 1).count(), 2);
        values.remove(0, &[1, 0]);
        values.remove_region(0, &[1], &[2]);
        assert_eq!(values.character(0, 1).count(), 0);
        values.replace_variable(0, [(vec![3, 0], Value::Int(6))].into_iter().collect());
        assert_eq!(values.character(0, 2).count(), 0);
        values.index_characters(0);
        assert_eq!(values.character(0, 3).count(), 1);
        values.remove_character(0, 3);
        assert_eq!(values.character(0, 3).count(), 0);
        values.retain_variables(|id| id != 1);
        assert_eq!(values.character(1, 1).count(), 0);
        assert!(values.is_empty());
    }

    #[test]
    fn flatten_matches_checked_multidimensional_indexing() {
        fn reference(dimensions: &[u32], indices: &[i64]) -> Option<usize> {
            if indices.len() > dimensions.len() {
                return None;
            }
            dimensions
                .iter()
                .enumerate()
                .try_fold(0_usize, |flat, (offset, dimension)| {
                    let index = *indices.get(offset).unwrap_or(&0);
                    if index < 0 || index >= i64::from(*dimension) {
                        return None;
                    }
                    flat.checked_mul(*dimension as usize)?
                        .checked_add(index as usize)
                })
        }
        for dimensions in [
            vec![],
            vec![0],
            vec![1],
            vec![u32::MAX],
            vec![2, 3],
            vec![2, 0],
            vec![u32::MAX; 3],
        ] {
            for indices in [
                vec![],
                vec![0],
                vec![1],
                vec![-1],
                vec![i64::MAX],
                vec![0, 0],
                vec![1, 2, 3],
                vec![0; 4],
            ] {
                assert_eq!(
                    flatten_index(&dimensions, &indices),
                    reference(&dimensions, &indices),
                    "{dimensions:?}/{indices:?}"
                );
            }
        }
    }

    fn layout(dimensions: Vec<u32>) -> VariableLayout {
        VariableLayout {
            dimensions,
            ..VariableLayout::default()
        }
    }

    #[test]
    fn sparse_reads_preserve_character_and_normalized_array_keys() {
        let layouts = [
            layout(vec![2, 3]),
            VariableLayout {
                character: true,
                ..layout(vec![3])
            },
        ];
        let scalars = [Value::Int(9), Value::Int(0)];
        let dense = [None, None];
        let sparse = SparseVariables::from([
            ((0, vec![1, 2]), Value::Int(7)),
            ((0, vec![1, 0]), Value::Int(3)),
            ((1, vec![4, 2]), Value::Int(8)),
        ]);
        let sparse_defaults = SparseDefaults::new();
        let store = VariableStore::new(&layouts, &scalars, &dense, &sparse, &sparse_defaults);
        assert_eq!(store.get(0, &[1, 2]), &Value::Int(7));
        assert_eq!(store.get(0, &[1, 2, 99]), &Value::Int(7));
        assert_eq!(store.get(0, &[1]), &Value::Int(3));
        assert_eq!(store.get(0, &[]), &Value::Int(9));
        assert_eq!(store.get(1, &[4, 2]), &Value::Int(8));
        assert_eq!(store.get(1, &[4]), &Value::Int(0));
        assert_eq!(store.get(1, &[4, 2, 0]), &Value::Int(0));
    }

    #[test]
    fn reads_and_writes_scalar_dense_and_sparse_values() {
        let layouts = vec![
            layout(vec![]),
            layout(vec![2, 3]),
            VariableLayout {
                dimensions: vec![4],
                value_type: ValueType::String,
                ..VariableLayout::default()
            },
        ];
        let mut scalars = vec![Value::Int(1), Value::Int(0), Value::Int(0)];
        let mut dense = vec![None, Some(vec![Value::Int(0); 6]), None];
        let mut dense_dirty = vec![None, Some(vec![false; 6]), None];
        let mut dense_dirty_indices = vec![None, Some(Vec::new()), None];
        let mut sparse = SparseVariables::new();
        let mut sparse_variable_ids = HashSet::default();
        let mut sparse_defaults = SparseDefaults::new();

        {
            let mut store = VariableStoreMut::new(
                &layouts,
                &mut scalars,
                &mut dense,
                &mut dense_dirty,
                &mut dense_dirty_indices,
                &mut sparse,
                &mut sparse_variable_ids,
                &mut sparse_defaults,
            );
            store.set(0, vec![], Value::Int(2));
            store.set(1, vec![1, 2], Value::Int(3));
            store.set(1, vec![1, 2], Value::Int(4));
            store.set(2, vec![7], Value::String("sparse"));
        }

        assert_eq!(sparse_variable_ids, [2].into_iter().collect::<HashSet<_>>());
        assert_eq!(dense_dirty_indices[1], Some(vec![5]));

        let store = VariableStore::new(&layouts, &scalars, &dense, &sparse, &sparse_defaults);
        assert_eq!(store.get(0, &[]), &Value::Int(2));
        assert_eq!(store.get(1, &[1, 2]), &Value::Int(4));
        assert_eq!(store.get(2, &[7]), &Value::String("sparse"));
        assert_eq!(store.get(1, &[2, 0]), &Value::Int(0));
        assert_eq!(store.get(2, &[8]), &Value::String(String::new()));
    }

    #[test]
    fn sparse_default_writes_remove_materialized_values() {
        let layouts = vec![VariableLayout {
            character: true,
            dimensions: vec![10],
            ..VariableLayout::default()
        }];
        let mut scalars = vec![Value::Int(0)];
        let mut dense = vec![None];
        let mut dense_dirty = vec![None];
        let mut dense_dirty_indices = vec![None];
        let mut sparse = SparseVariables::new();
        let mut sparse_variable_ids = HashSet::default();
        let mut sparse_defaults = SparseDefaults::new();
        let mut store = VariableStoreMut::new(
            &layouts,
            &mut scalars,
            &mut dense,
            &mut dense_dirty,
            &mut dense_dirty_indices,
            &mut sparse,
            &mut sparse_variable_ids,
            &mut sparse_defaults,
        );

        store.set(0, vec![3, 1], Value::Int(7));
        assert_eq!(store.sparse.len(), 1);
        assert!(store.sparse_variable_ids.contains(&0));
        store.set(0, vec![3, 1], Value::Int(0));
        assert!(store.sparse.is_empty());
    }

    #[test]
    fn sparse_store_uses_nonzero_integer_defaults() {
        let layouts = vec![VariableLayout {
            default_int: 7,
            dimensions: vec![10],
            ..VariableLayout::default()
        }];
        let mut scalars = vec![Value::Int(7)];
        let mut dense = vec![None];
        let mut dense_dirty = vec![None];
        let mut dense_dirty_indices = vec![None];
        let mut sparse = SparseVariables::new();
        let mut sparse_variable_ids = HashSet::default();
        let mut sparse_defaults = SparseDefaults::new();
        let mut store = VariableStoreMut::new(
            &layouts,
            &mut scalars,
            &mut dense,
            &mut dense_dirty,
            &mut dense_dirty_indices,
            &mut sparse,
            &mut sparse_variable_ids,
            &mut sparse_defaults,
        );

        store.set(0, vec![3], Value::Int(7));
        assert!(store.sparse.is_empty());
        store.set(0, vec![4], Value::Int(0));
        assert_eq!(store.sparse.get(0, &[4]), Some(&Value::Int(0)));

        let store = VariableStore::new(&layouts, &scalars, &dense, &sparse, &sparse_defaults);
        assert_eq!(store.get(0, &[3]), &Value::Int(7));
        assert_eq!(store.get(0, &[4]), &Value::Int(0));
        assert_eq!(store.get(0, &[5]), &Value::Int(7));
    }

    #[test]
    fn computes_partial_multidimensional_indices() {
        assert_eq!(flatten_index(&[2, 3], &[]), Some(0));
        assert_eq!(flatten_index(&[2, 3], &[1]), Some(3));
        assert_eq!(flatten_index(&[2, 3], &[1, 2]), Some(5));
        assert_eq!(flatten_index(&[2, 3], &[2]), None);
        assert_eq!(flatten_index(&[2, 3], &[0, 0, 0]), None);
        assert_eq!(unflatten_index(&[2, 3], 0), Some(vec![0, 0]));
        assert_eq!(unflatten_index(&[2, 3], 4), Some(vec![1, 1]));
        assert_eq!(unflatten_index(&[2, 3], 6), None);
    }

    #[test]
    fn distinguishes_clamped_and_checked_array_ranges() {
        assert_eq!(clamped_array_range(2, Some(8), 5), Some((2, 5)));
        assert_eq!(checked_array_range(2, Some(3), 5), Some((2, 5)));
        assert_eq!(checked_array_range(2, Some(4), 5), None);
        assert_eq!(clamped_array_range(5, None, 5), None);
    }

    #[test]
    fn copies_the_coordinate_intersection_of_multidimensional_arrays() {
        let source = (0..6).map(Value::Int).collect::<Vec<_>>();
        let mut destination = vec![Value::Int(-1); 6];
        assert!(copy_array_intersection(
            &source,
            &[2, 3],
            &mut destination,
            &[3, 2]
        ));
        assert_eq!(
            destination,
            [
                Value::Int(0),
                Value::Int(1),
                Value::Int(3),
                Value::Int(4),
                Value::Int(-1),
                Value::Int(-1)
            ]
        );
    }

    #[test]
    fn reorders_complete_multidimensional_rows() {
        let mut values = (0..6).map(Value::Int).collect::<Vec<_>>();
        assert!(reorder_array_rows(&mut values, &[3, 2], &[2, 0, 1]));
        assert_eq!(
            values,
            [
                Value::Int(4),
                Value::Int(5),
                Value::Int(0),
                Value::Int(1),
                Value::Int(2),
                Value::Int(3)
            ]
        );
    }
}
