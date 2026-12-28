use super::*;
use std::borrow::Cow;

pub(in crate::vm) const SPARSE_FIRST_LENGTH: usize = 65_536;
pub(in crate::vm) const SPARSE_FIRST_NONDEFAULT_LIMIT: usize = 256;

fn array_find_candidate_text(value: &Value) -> Option<Cow<'_, str>> {
    match value {
        Value::Text(EraString::Utf8(value))
            if value.len() <= super::collection_builtin::MAX_ARRAY_FIND_CACHE_KEY_BYTES =>
        {
            Some(Cow::Borrowed(value))
        }
        Value::Text(EraString::Utf16(value))
            if value.len() <= super::collection_builtin::MAX_ARRAY_FIND_CACHE_KEY_BYTES / 4 =>
        {
            String::from_utf16(value).ok().map(Cow::Owned)
        }
        Value::Text(_) => None,
        Value::Int(value) => Some(Cow::Owned(value.to_string())),
        Value::Empty => Some(Cow::Borrowed("")),
    }
}

impl RuntimeMetadata {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn promotes_sparse_writes(&self, variable: VariableId) -> bool {
        self.frame_dense_lengths[variable as usize].is_some_and(|n| n >= SPARSE_FIRST_LENGTH)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub(super) id: VariableId,
    pub(super) index: Option<i64>,
}

impl Slot {
    pub(super) fn fixed(
        program: &Program,
        id: VariableId,
        indices: &[ExprCode],
        write: bool,
    ) -> Option<Self> {
        Self::typed(program, id, indices, write, ValueType::Integer)
    }

    pub(super) fn typed(
        program: &Program,
        id: VariableId,
        indices: &[ExprCode],
        write: bool,
        kind: ValueType,
    ) -> Option<Self> {
        let layout = program.variable_layouts.get(id as usize)?;
        if layout.character
            || layout.reference
            || layout.forbidden
            || (write && layout.constant)
            || layout.computed != brera_core::ComputedVariable::None
            || layout.value_type != kind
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

impl SparsePositions {
    fn new(entries: &[(Vec<i64>, Value)]) -> Self {
        Self {
            slots: entries
                .iter()
                .enumerate()
                .map(|(i, (key, _))| (key.clone(), i + 1))
                .collect(),
            ranks: Vec::new(),
        }
    }

    fn rank(&self, mut slot: usize) -> usize {
        if self.ranks.is_empty() {
            return slot;
        }
        let mut rank = 0;
        while slot > 0 {
            rank += self.ranks[slot - 1];
            slot &= slot - 1;
        }
        rank
    }

    fn position(&self, key: &[i64]) -> Option<usize> {
        self.slots.get(key).map(|&slot| self.rank(slot) - 1)
    }

    fn insert(&mut self, key: Vec<i64>) {
        if self.ranks.is_empty() {
            self.slots.insert(key, self.slots.len() + 1);
            return;
        }
        let slot = self.ranks.len() + 1;
        let first = slot - (slot & slot.wrapping_neg());
        let count = self.slots.len() - self.rank(first) + 1;
        self.ranks.push(count);
        self.slots.insert(key, slot);
    }

    fn remove(&mut self, key: &[i64]) {
        let mut slot = self.slots.remove(key).expect("indexed key");
        if self.ranks.is_empty() {
            let len = self.slots.len() + 1;
            if slot == len {
                return;
            }
            self.ranks = (1..=len).map(|i| i & i.wrapping_neg()).collect();
        }
        while slot <= self.ranks.len() {
            self.ranks[slot - 1] -= 1;
            slot += slot & slot.wrapping_neg();
        }
    }
}

impl LiveReferenceStorage {
    pub(super) fn new(frame: FrameVariableState) -> Self {
        Self {
            frame,
            positions: OnceLock::new(),
        }
    }

    pub(super) fn frame_mut(&mut self) -> &mut FrameVariableState {
        self.positions.take();
        &mut self.frame
    }

    fn position(&self, indices: &[i64], build: bool) -> Option<usize> {
        let entries = &self.frame.sparse;
        if build && entries.len() >= SPARSE_FIRST_NONDEFAULT_LIMIT {
            self.positions.get_or_init(|| SparsePositions::new(entries));
        }
        match self.positions.get() {
            Some(index) => index.position(indices),
            None => entries.iter().position(|(saved, _)| saved == indices),
        }
    }

    fn set_sparse(&mut self, indices: Vec<i64>, value: Value, is_default: bool) {
        if let Some(position) = self.position(&indices, !is_default) {
            if !is_default {
                self.frame.sparse[position].1 = value;
                return;
            }
            self.frame.sparse.remove(position);
            if let Some(index) = self.positions.get_mut() {
                index.remove(&indices);
                if index.ranks.len()
                    > self
                        .frame
                        .sparse
                        .len()
                        .saturating_mul(2)
                        .saturating_add(SPARSE_FIRST_NONDEFAULT_LIMIT)
                {
                    self.positions.take();
                }
            }
        } else if !is_default {
            if let Some(index) = self.positions.get_mut() {
                index.insert(indices.clone());
            }
            self.frame.sparse.push((indices, value));
        }
    }
}

fn enumeration_upper(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            let point = character as u32;
            if let Some(mapped) = match point {
                0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => char::from_u32(point + 8),
                0x1fb3 => Some('\u{1fbc}'),
                0x1fc3 => Some('\u{1fcc}'),
                0x1ff3 => Some('\u{1ffc}'),
                0xa7cf | 0xa7d3 | 0xa7d5 => char::from_u32(point - 1),
                0x16ea0..=0x16ed3 => Some(character),
                _ => None,
            } {
                return mapped;
            }
            let mut uppercase = character.to_uppercase();
            let first = uppercase.next().unwrap_or(character);
            if uppercase.next().is_some() {
                character
            } else {
                first
            }
        })
        .collect()
}

fn fill_dense_default_range(
    values: &mut [Value],
    dirty: &mut [bool],
    dirty_indices: &mut Vec<usize>,
    dimensions: &[u32],
    range: &[u32],
    value: &Value,
    default: &Value,
) {
    if dimensions.len() != range.len()
        || range
            .iter()
            .zip(dimensions)
            .any(|(saved, current)| *saved == 0 || *saved > *current)
    {
        return;
    }
    let mut indices = vec![0_i64; dimensions.len()];
    loop {
        if let Some(flat) = flatten_index(dimensions, &indices)
            && let Some(slot) = values.get_mut(flat)
        {
            *slot = value.clone();
            if value != default
                && let Some(flag) = dirty.get_mut(flat)
                && !*flag
            {
                *flag = true;
                dirty_indices.push(flat);
            }
        }
        let mut advanced = false;
        for (index, limit) in indices.iter_mut().zip(range).rev() {
            *index += 1;
            if *index < i64::from(*limit) {
                advanced = true;
                break;
            }
            *index = 0;
        }
        if !advanced {
            break;
        }
    }
}

impl Vm {
    pub(super) fn fixed_integer(&self, cell: Slot) -> Option<i64> {
        if self.is_reference_storage_bound(cell.id) {
            return None;
        }
        let index = cell.index.unwrap_or(0) as usize;
        let direct = if let Some(values) = self.data.dense_variables[cell.id as usize].as_ref() {
            values.get(index)
        } else if cell.index.is_none() {
            self.data.variables.get(cell.id as usize)
        } else {
            None
        };
        if let Some(Value::Int(value)) = direct {
            return Some(*value);
        }
        self.plain_integer_at(cell.id, cell.index.as_slice())
    }

    pub(super) fn write_integer_slot(&mut self, slot: Slot, value: i64) {
        self.write_slot(slot, Value::Int(value));
    }

    pub(super) fn write_slot(&mut self, slot: Slot, value: Value) {
        if let Some(index) = slot.index
            && self.data.dense_variables[slot.id as usize].is_some()
        {
            self.invalidate_array_find_cell(slot.id, &[index], &value);
            self.variable_store_mut()
                .set_dense(slot.id, index as usize, value);
        } else if slot.index.is_none() && self.data.dense_variables[slot.id as usize].is_none() {
            self.data.variables[slot.id as usize] = value;
        } else {
            self.set_internal_resolved(slot.id, slot.index.as_slice().to_vec(), value);
        }
    }

    pub(in crate::vm) fn capture_target(
        &self,
        mut target: VariableTarget,
        span: Span,
    ) -> Result<VariableTarget, VmEvent> {
        target.variable = self.resolve_reference_checked(target.variable, span)?;
        let Some(layout) = self.resolved_layout(target.variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.character && target.indices.len() <= layout.dimensions.len() {
            target
                .indices
                .resize_with(layout.dimensions.len(), || vec![ExprOp::Int(0)].into());
            target
                .indices
                .insert(0, vec![ExprOp::Int(self.target_slot())].into());
        }
        Ok(target)
    }
    pub(in crate::vm) fn clear_array_find_cache(&mut self) {
        #[cfg(feature = "vm-profile")]
        self.profile
            .search_global_clear(self.array_find_cache_entries, self.array_find_cache_bytes);
        self.reset_array_find_cache();
    }

    pub(super) fn reset_array_find_cache(&mut self) {
        self.array_find_cache.clear();
        self.array_find_cache_entries = 0;
        self.array_find_cache_bytes = 0;
    }

    pub(in crate::vm) fn named_index(
        &self,
        variable: VariableId,
        key: &brera_core::EraString,
        dimension: Option<i64>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout_variable = self.reference_storage_layout(variable);
        let character = self
            .resolved_layout(variable)
            .is_some_and(|layout| layout.character);
        let dimension = match dimension {
            Some(value) if value < 1 => {
                return Err(self.fault(
                    "E_GETNUM_DIMENSION",
                    "GETNUM dimension must be at least 1",
                    span,
                ));
            }
            Some(value) => u32::try_from(value - 1)
                .ok()
                .and_then(|value| value.checked_add(u32::from(character)))
                .ok_or_else(|| {
                    self.fault(
                        "E_GETNUM_DIMENSION",
                        "GETNUM dimension is out of range",
                        span,
                    )
                })?,
            None => u32::from(character),
        };
        let Some(key) = key.as_str() else {
            return Ok(-1);
        };
        if let Some(index) = self
            .dynamic_index_names
            .get(&(layout_variable, dimension as usize))
            .and_then(|names| names.get(key))
            .copied()
        {
            return Ok(index);
        }
        if dimension == 1
            && self
                .program
                .variables
                .get(layout_variable as usize)
                .is_some_and(|name| matches!(name.as_str(), "NAME" | "CALLNAME" | "RELATION"))
            && let Some(index) = self.character_template_name_index(key)
        {
            return Ok(index);
        }
        Ok(-1)
    }

    pub(super) fn getnumb_index(
        &mut self,
        variable: VariableId,
        key: &EraString,
        second_name: &Value,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout_variable = self.reference_storage_layout(variable);
        let name = self
            .program
            .variables
            .get(layout_variable as usize)
            .map(String::as_str);
        let Some(key) = key.as_str().filter(|key| !key.is_empty()) else {
            return Ok(-1);
        };
        if name == Some("CDFLAG") {
            return Err(self.fault(
                "E_GETNUM_DIMENSION",
                "GETNUMB requires a specific CDFLAG name dictionary",
                span,
            ));
        }
        let provenance = &self.program.index_name_provenance;
        let result = {
            let primary = provenance
                .primary
                .binary_search_by(|entry| {
                    entry
                        .variable
                        .cmp(&layout_variable)
                        .then_with(|| entry.name.as_str().cmp(key))
                })
                .ok()
                .map(|index| provenance.primary[index].index);
            let character = matches!(name, Some("NAME" | "CALLNAME" | "RELATION"))
                .then(|| self.character_template_name_index(key))
                .flatten();
            primary
                .or(character)
                .or_else(|| {
                    let name = dynamic_name_string(second_name)?;
                    let dictionary = provenance
                        .erd
                        .binary_search_by(|entry| entry.name.as_str().cmp(&name))
                        .ok()?;
                    let entries = &provenance.erd[dictionary].entries;
                    entries
                        .binary_search_by(|entry| entry.name.as_str().cmp(key))
                        .ok()
                        .map(|index| entries[index].index)
                })
                .unwrap_or(-1)
        };
        Ok(result)
    }

    fn character_template_name_index(&self, key: &str) -> Option<i64> {
        character_template_names(&self.program)
            .filter_map(|(name, index)| (name == key).then_some(index))
            .min()
    }

    pub(in crate::vm) fn eval_target(
        &mut self,
        target: &VariableTarget,
        span: Span,
    ) -> Result<(VariableId, Vec<i64>), VmEvent> {
        let variable = self.resolve_reference_checked(target.variable, span)?;
        let mut indices = Vec::with_capacity(target.indices.len());
        for (dimension, index) in target.indices.iter().enumerate() {
            if let Some(value) = self.single_integer(index) {
                indices.push(value);
                continue;
            }
            let value = self.eval_non_suspending(
                index.clone(),
                span,
                "variable target indices cannot suspend execution",
            )?;
            indices.push(self.variable_index(
                variable,
                dimension,
                target.indices.len(),
                value,
                span,
            )?);
        }
        if self
            .resolved_layout(variable)
            .is_none_or(|layout| layout.character)
        {
            indices = self.normalize_variable_indices(variable, &indices, span)?;
        }
        Ok((variable, indices))
    }

    pub(in crate::vm) fn variable_index(
        &self,
        variable: VariableId,
        dimension: usize,
        supplied_dimensions: usize,
        value: Value,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout_variable = self.reference_storage_layout(variable);
        let layout = self.resolved_layout(variable);
        let character = layout.is_some_and(|layout| layout.character);
        let shorthand = character
            && layout.is_some_and(|layout| supplied_dimensions == layout.dimensions.len());
        let dimension = dimension + usize::from(shorthand);
        match value {
            Value::Text(name) if !character || dimension > 0 => Ok(self
                .dynamic_index_names
                .get(&(layout_variable, dimension))
                .and_then(|names| name.as_str().and_then(|name| names.get(name)))
                .copied()
                .unwrap_or(-1)),
            value => Ok(value.as_int()),
        }
    }

    pub(in crate::vm) fn resolve_value_indices(
        &self,
        variable: VariableId,
        values: &[Value],
        span: Span,
    ) -> Result<Vec<i64>, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let supplied_dimensions = values.len();
        values
            .iter()
            .cloned()
            .enumerate()
            .map(|(dimension, value)| {
                self.variable_index(variable, dimension, supplied_dimensions, value, span)
            })
            .collect()
    }

    pub(in crate::vm) fn resolve_target_indices(
        &self,
        variable: VariableId,
        values: &[Value],
        span: Span,
    ) -> Result<Vec<i64>, VmEvent> {
        let (variable, indices) = self.evaluate_target_indices(variable, values, span)?;
        self.normalize_variable_indices(variable, &indices, span)
    }

    pub(in crate::vm) fn evaluate_target_indices(
        &self,
        variable: VariableId,
        values: &[Value],
        span: Span,
    ) -> Result<(VariableId, Vec<i64>), VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let supplied_dimensions = values.len();
        let mut indices = Vec::with_capacity(supplied_dimensions);
        for (dimension, value) in values.iter().cloned().enumerate() {
            let index =
                self.variable_index(variable, dimension, supplied_dimensions, value, span)?;
            if matches!(values[dimension], Value::Text(_)) && index < 0 {
                return Err(self.fault("E_INDEX_NAME", "target index name is not defined", span));
            }
            indices.push(index);
        }
        Ok((variable, indices))
    }

    pub(in crate::vm) fn finish_enumerate_names(
        &mut self,
        registry: NameRegistry,
        operation: NameMatch,
        keyword: &str,
        output: Option<(VariableId, Vec<i64>)>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let variable = if let Some((variable, indices)) = output {
            if !indices.is_empty() {
                return Err(self.fault(
                    "E_ENUMNAME_OUTPUT",
                    "name enumeration output cannot be indexed",
                    span,
                ));
            }
            self.resolve_reference_checked(variable, span)?
        } else {
            self.resolve_variable("RESULTS").ok_or_else(|| {
                self.fault(
                    "E_ENUMNAME_OUTPUT",
                    "RESULTS output storage is unavailable",
                    span,
                )
            })?
        };
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.value_type != ValueType::String
            || layout.character
            || layout.constant
            || layout.dimensions.len() != 1
        {
            return Err(self.fault(
                "E_ENUMNAME_OUTPUT",
                "name enumeration output must be a mutable one-dimensional string array",
                span,
            ));
        }
        let capacity = self.dense_values_len(variable).unwrap_or(0);
        let capacity = capacity.max(
            self.data
                .frame_dense_lengths
                .get(variable as usize)
                .copied()
                .flatten()
                .unwrap_or(0),
        );
        let names = match registry {
            NameRegistry::Function => self
                .program
                .functions
                .iter()
                .filter(|function| {
                    function.callable
                        && self
                            .program
                            .dispatch_chains
                            .get(function.id as usize)
                            .is_some_and(|chain| !chain.is_empty())
                        && (!function.event
                            || self.program.project_config.runtime_flag("CompatiCallEvent"))
                })
                .map(|function| {
                    let display_name = if function.source_name.is_empty() {
                        &function.name
                    } else {
                        &function.source_name
                    };
                    (enumeration_upper(display_name), display_name.clone())
                })
                .collect::<Vec<_>>(),
            NameRegistry::Macro => self
                .program
                .macro_names
                .iter()
                .map(|name| (enumeration_upper(name), name.clone()))
                .collect(),
            NameRegistry::Variable => self
                .program
                .public_variable_names
                .iter()
                .map(|name| (enumeration_upper(name), name.clone()))
                .collect(),
        };
        let keyword = enumeration_upper(keyword);
        let matches = if keyword.is_empty() {
            Vec::new()
        } else {
            names
                .into_iter()
                .filter(|(match_name, _)| match operation {
                    NameMatch::BeginsWith => match_name.starts_with(keyword.as_str()),
                    NameMatch::EndsWith => match_name.ends_with(keyword.as_str()),
                    NameMatch::Contains => match_name.contains(keyword.as_str()),
                })
                .take(capacity)
                .map(|(_, display_name)| display_name)
                .collect::<Vec<_>>()
        };
        for (index, name) in matches.iter().enumerate() {
            self.set_checked(
                variable,
                vec![index as i64],
                Value::String(name.clone()),
                span,
            )?;
        }
        Ok(matches.len() as i64)
    }

    pub(in crate::vm) fn resolve_reference(&self, mut variable: VariableId) -> Option<VariableId> {
        for _ in 0..=self.program.variables.len() {
            if self.data.reference_storage_bindings.contains_key(&variable) {
                return Some(variable);
            }
            let layout = self.program.variable_layouts.get(variable as usize)?;
            if !layout.reference {
                return Some(variable);
            }
            variable = *self.data.reference_bindings.get(&variable)?;
        }
        None
    }

    pub(in crate::vm) fn resolve_reference_checked(
        &self,
        variable: VariableId,
        span: Span,
    ) -> Result<VariableId, VmEvent> {
        self.resolve_reference(variable).ok_or_else(|| {
            self.fault(
                "E_REF_UNBOUND",
                "reference variable is unbound or cyclic",
                span,
            )
        })
    }

    pub(in crate::vm) fn reference_storage_layout(&self, variable: VariableId) -> VariableId {
        self.data
            .reference_storage_bindings
            .get(&variable)
            .and_then(|storage| self.data.reference_storages.get(storage))
            .map_or(variable, |stored| stored.frame.variable)
    }

    pub(super) fn is_reference_storage_bound(&self, variable: VariableId) -> bool {
        self.reference_storage_binding(variable).is_some()
    }

    pub(super) fn array_storage_identity(&self, variable: VariableId) -> (u64, VariableId) {
        self.reference_storage_binding(variable)
            .map_or((0, variable), |storage| (storage, 0))
    }

    pub(super) fn dense_values_len(&self, variable: VariableId) -> Option<usize> {
        let layout_variable = self.reference_storage_layout(variable);
        if let Some(length) = self
            .data
            .dense_variables
            .get(variable as usize)
            .and_then(Option::as_ref)
            .map(Vec::len)
        {
            return Some(length);
        }
        self.reference_storage_binding(variable)
            .and_then(|storage| self.data.reference_storages.get(&storage))
            .and_then(|stored| stored.frame.dense.as_ref().map(Vec::len))
            .or_else(|| {
                self.data
                    .frame_dense_lengths
                    .get(layout_variable as usize)
                    .copied()
                    .flatten()
            })
            .or_else(|| {
                self.program
                    .variable_layouts
                    .get(layout_variable as usize)
                    .and_then(|layout| {
                        layout
                            .dimensions
                            .iter()
                            .try_fold(1_usize, |length, dimension| {
                                length.checked_mul(*dimension as usize)
                            })
                    })
            })
    }

    pub(in crate::vm) fn resolved_layout(
        &self,
        variable: VariableId,
    ) -> Option<&brera_core::VariableLayout> {
        self.program
            .variable_layouts
            .get(self.reference_storage_layout(variable) as usize)
    }

    pub(super) fn read_dense_values(&self, variable: VariableId) -> Option<Vec<Value>> {
        let layout = self.resolved_layout(variable)?;
        let length = layout
            .dimensions
            .iter()
            .try_fold(1_usize, |length, dimension| {
                length.checked_mul(*dimension as usize)
            })?;
        let state = match self.reference_storage_binding(variable) {
            Some(storage) => Some(&self.data.reference_storages.get(&storage)?.frame),
            None => None,
        };
        let dense = match state {
            Some(state) => state.dense.as_ref(),
            None => self.data.dense_variables.get(variable as usize)?.as_ref(),
        };
        if let Some(values) = dense {
            return (values.len() == length).then(|| values.clone());
        }
        if length > MAX_EAGER_DENSE_ENTRIES {
            return None;
        }
        if let Some(state) = state.filter(|_| !layout.character) {
            let mut overrides = Vec::new();
            if !state.sparse.is_empty() {
                overrides.resize(length, None);
                for (indices, value) in state.sparse.iter().rev() {
                    if indices.len() == layout.dimensions.len()
                        && let Some(index) = flatten_index(&layout.dimensions, indices)
                        && let Some(slot) = overrides.get_mut(index)
                    {
                        *slot = Some(value);
                    }
                }
            }
            return (0..length)
                .map(|index| {
                    if let Some(Some(value)) = overrides.get(index) {
                        return Some((*value).clone());
                    }
                    if state.sparse_defaults.is_empty() {
                        return Some(state.scalar.clone());
                    }
                    let indices = unflatten_index(&layout.dimensions, index)?;
                    Some(Self::reference_storage_default_value(state, layout, &indices).clone())
                })
                .collect();
        }
        (0..length)
            .map(|index| {
                let indices = unflatten_index(&layout.dimensions, index)?;
                Some(self.get_resolved(variable, &indices).clone())
            })
            .collect()
    }

    pub(super) fn write_dense_values(&mut self, variable: VariableId, values: &[Value]) -> bool {
        let layout_variable = self.reference_storage_layout(variable);
        let Some(layout) = self
            .program
            .variable_layouts
            .get(layout_variable as usize)
            .cloned()
        else {
            return false;
        };
        let Some(length) = layout
            .dimensions
            .iter()
            .try_fold(1_usize, |length, dimension| {
                length.checked_mul(*dimension as usize)
            })
        else {
            return false;
        };
        if values.len() != length {
            return false;
        }
        if self.is_reference_storage_bound(variable) {
            if self.write_reference_storage_values(variable, &layout, values) {
                self.mark_dense_dirty(variable);
                return true;
            }
            for (index, value) in values.iter().cloned().enumerate() {
                let Some(indices) = unflatten_index(&layout.dimensions, index) else {
                    return false;
                };
                self.set_internal(variable, indices, value);
            }
            self.mark_dense_dirty(variable);
            return true;
        }
        let Some(destination) = self
            .data
            .dense_variables
            .get_mut(variable as usize)
            .and_then(Option::as_mut)
        else {
            for (index, value) in values.iter().cloned().enumerate() {
                let Some(indices) = unflatten_index(&layout.dimensions, index) else {
                    return false;
                };
                self.set_internal(variable, indices, value);
            }
            return true;
        };
        if destination.len() != values.len() {
            return false;
        }
        destination.clone_from_slice(values);
        self.mark_dense_dirty(variable);
        true
    }

    fn write_reference_storage_values(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        values: &[Value],
    ) -> bool {
        let Some(storage) = self.reference_storage_binding(variable) else {
            return false;
        };
        let Some(state) = self
            .data
            .reference_storages
            .get(&storage)
            .map(|stored| &stored.frame)
        else {
            return false;
        };
        if layout.character {
            return false;
        }
        let mut present = Vec::new();
        if let Some(dense) = &state.dense {
            if dense.len() != values.len() {
                return false;
            }
        } else {
            present.resize(values.len(), false);
            for (indices, _) in &state.sparse {
                if indices.len() != layout.dimensions.len() {
                    return false;
                }
                let Some(index) = flatten_index(&layout.dimensions, indices) else {
                    return false;
                };
                let Some(seen) = present.get_mut(index) else {
                    return false;
                };
                if std::mem::replace(seen, true) {
                    return false;
                }
            }
        }
        self.invalidate_reference_storage_caches(storage);
        let state = self
            .data
            .reference_storages
            .get_mut(&storage)
            .unwrap()
            .frame_mut();
        if let Some(dense) = &mut state.dense {
            dense.clone_from_slice(values);
            return true;
        }
        let mut entries = std::mem::take(&mut state.sparse);
        entries.retain_mut(|(indices, value)| {
            let index = flatten_index(&layout.dimensions, indices).unwrap();
            let next = &values[index];
            if next == Self::reference_storage_default_value(state, layout, indices) {
                false
            } else {
                *value = next.clone();
                true
            }
        });
        for (index, value) in values.iter().enumerate() {
            if present[index] || (state.sparse_defaults.is_empty() && value == &state.scalar) {
                continue;
            }
            let indices = unflatten_index(&layout.dimensions, index).unwrap();
            if value != Self::reference_storage_default_value(state, layout, &indices) {
                entries.push((indices, value.clone()));
            }
        }
        state.sparse = entries;
        true
    }

    pub(super) fn read_reference_range(
        &self,
        variable: VariableId,
        prefix: &[i64],
        start: usize,
        end: usize,
    ) -> Option<Vec<Value>> {
        let storage = self.reference_storage_binding(variable)?;
        let state = &self.data.reference_storages.get(&storage)?.frame;
        let layout = self.resolved_layout(variable)?;
        if state.dense.is_some() {
            return None;
        }
        let mut indices = prefix.to_vec();
        indices.push(start as i64);
        if !layout.character {
            indices = normalized_multi_indices(&layout.dimensions, indices);
        }
        let axis = prefix.len();
        let mut overrides = vec![None; end - start];
        for (saved, value) in state.sparse.iter().rev() {
            if saved.len() == indices.len()
                && saved
                    .iter()
                    .enumerate()
                    .all(|(i, value)| i == axis || *value == indices[i])
                && let Ok(index) = usize::try_from(saved[axis])
                && (start..end).contains(&index)
            {
                overrides[index - start] = Some(value);
            }
        }
        Some(
            (start..end)
                .map(|index| {
                    indices[axis] = index as i64;
                    overrides[index - start]
                        .unwrap_or_else(|| {
                            Self::reference_storage_default_value(state, layout, &indices)
                        })
                        .clone()
                })
                .collect(),
        )
    }

    pub(super) fn write_reference_range(
        &mut self,
        variable: VariableId,
        prefix: &[i64],
        start: usize,
        values: &[Value],
    ) -> bool {
        let Some(storage) = self.reference_storage_binding(variable) else {
            return false;
        };
        let Some(state) = self
            .data
            .reference_storages
            .get(&storage)
            .map(|stored| &stored.frame)
        else {
            return false;
        };
        let Some(layout) = self.resolved_layout(variable).cloned() else {
            return false;
        };
        if state.dense.is_some() {
            return false;
        }
        let mut indices = prefix.to_vec();
        indices.push(start as i64);
        if !layout.character {
            indices = normalized_multi_indices(&layout.dimensions, indices);
        }
        let axis = prefix.len();
        let end = start + values.len();
        let offset = |saved: &[i64]| {
            if saved.len() != indices.len()
                || !saved
                    .iter()
                    .enumerate()
                    .all(|(i, value)| i == axis || *value == indices[i])
            {
                return None;
            }
            usize::try_from(saved[axis])
                .ok()
                .filter(|index| (start..end).contains(index))
                .map(|index| index - start)
        };
        let mut present = vec![false; values.len()];
        for (saved, _) in &state.sparse {
            if let Some(index) = offset(saved)
                && std::mem::replace(&mut present[index], true)
            {
                return false;
            }
        }
        self.invalidate_reference_storage_caches(storage);
        let state = self
            .data
            .reference_storages
            .get_mut(&storage)
            .unwrap()
            .frame_mut();
        let mut entries = std::mem::take(&mut state.sparse);
        entries.retain_mut(|(saved, value)| {
            let Some(index) = offset(saved) else {
                return true;
            };
            let next = &values[index];
            if next == Self::reference_storage_default_value(state, &layout, saved) {
                false
            } else {
                *value = next.clone();
                true
            }
        });
        for (index, value) in values.iter().enumerate() {
            if present[index] {
                continue;
            }
            let mut saved = indices.clone();
            saved[axis] = (start + index) as i64;
            if value != Self::reference_storage_default_value(state, &layout, &saved) {
                entries.push((saved, value.clone()));
            }
        }
        state.sparse = entries;
        true
    }

    pub(in crate::vm) fn get(&self, id: VariableId, indices: &[i64]) -> &Value {
        let id = self.resolve_reference(id).unwrap_or(id);
        self.get_resolved(id, indices)
    }

    pub(in crate::vm) fn get_resolved(&self, id: VariableId, indices: &[i64]) -> &Value {
        if !self.data.reference_storage_bindings.is_empty()
            && let Some(storage) = self.data.reference_storage_bindings.get(&id).copied()
            && let Some(state) = self.data.reference_storages.get(&storage)
        {
            return self.get_reference_storage(state, indices);
        }
        VariableStore::new(
            &self.program.variable_layouts,
            &self.data.variables,
            &self.data.dense_variables,
            &self.data.indexed_variables,
            &self.data.sparse_defaults,
        )
        .get(id, indices)
    }

    fn get_reference_storage<'a>(
        &'a self,
        storage: &'a LiveReferenceStorage,
        indices: &[i64],
    ) -> &'a Value {
        let state = &storage.frame;
        let Some(layout) = self.program.variable_layouts.get(state.variable as usize) else {
            return &Value::Empty;
        };
        if let Some(values) = state.dense.as_ref() {
            return flatten_index(&layout.dimensions, indices)
                .and_then(|index| values.get(index))
                .unwrap_or_else(|| Self::reference_storage_default_value(state, layout, indices));
        }
        let indices = if layout.character {
            indices.to_vec()
        } else {
            normalized_multi_indices(&layout.dimensions, indices.to_vec())
        };
        storage
            .position(&indices, true)
            .map(|position| &state.sparse[position])
            .map_or_else(
                || Self::reference_storage_default_value(state, layout, &indices),
                |(_, value)| value,
            )
    }

    fn reference_storage_default_value<'a>(
        state: &'a FrameVariableState,
        layout: &brera_core::VariableLayout,
        indices: &[i64],
    ) -> &'a Value {
        state
            .sparse_defaults
            .iter()
            .rev()
            .find(|(prefix, dimensions, _)| {
                let character = indices.first().copied();
                let indices = if layout.character {
                    indices.get(1..).unwrap_or_default()
                } else {
                    indices
                };
                indices.len() >= dimensions.len()
                    && indices
                        .iter()
                        .zip(dimensions)
                        .all(|(index, dimension)| *index >= 0 && *index < i64::from(*dimension))
                    && (!layout.character || prefix.first().copied() == character)
            })
            .map_or(&state.scalar, |(_, _, value)| value)
    }

    pub(in crate::vm) fn random_state_variable(
        &self,
        variable: VariableId,
        span: Span,
    ) -> Result<VariableId, VmEvent> {
        let valid = self
            .program
            .variable_layouts
            .get(variable as usize)
            .is_some_and(|layout| {
                !layout.forbidden
                    && !layout.constant
                    && layout.value_type == ValueType::Integer
                    && layout.dimensions.as_slice() == [crate::rng::SERIALIZED_STATE_SIZE as u32]
            });
        if !valid {
            return Err(self.fault(
                "E_RANDDATA_LAYOUT",
                "RANDDATA must be a mutable integer array with 625 elements",
                span,
            ));
        }
        Ok(variable)
    }

    pub(in crate::vm) fn dump_random_state(
        &mut self,
        variable: VariableId,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.random_state_variable(variable, span)?;
        for (index, value) in self.data.rng.serialized_state().into_iter().enumerate() {
            self.set_checked(variable, vec![index as i64], Value::Int(value), span)?;
        }
        Ok(())
    }

    pub(in crate::vm) fn init_random_state(
        &mut self,
        variable: VariableId,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.random_state_variable(variable, span)?;
        let mut values = Vec::with_capacity(crate::rng::SERIALIZED_STATE_SIZE);
        for index in 0..crate::rng::SERIALIZED_STATE_SIZE {
            values.push(self.get_checked(variable, &[index as i64], span)?.as_int());
        }
        if !self.data.rng.restore_serialized_state(&values) {
            return Err(self.fault(
                "E_RANDDATA_STATE",
                "RANDDATA contains an invalid SFMT state index",
                span,
            ));
        }
        Ok(())
    }

    pub(in crate::vm) fn get_checked(
        &mut self,
        id: VariableId,
        indices: &[i64],
        span: Span,
    ) -> Result<Value, VmEvent> {
        let id = self.resolve_reference_checked(id, span)?;
        let layout_variable = self.reference_storage_layout(id);
        let Some(layout) = self.program.variable_layouts.get(layout_variable as usize) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        let computed = layout.computed;
        if !layout.character {
            if computed != ComputedVariable::None {
                return self.computed_value(computed, id, indices, span);
            }
            let Some(flat) = flatten_index(&layout.dimensions, indices) else {
                return Err(self.indexed_fault(
                    "E_INDEX_RANGE",
                    "array index is out of range",
                    span,
                    id,
                    indices,
                ));
            };
            if self.data.reference_storage_bindings.is_empty()
                && let Some(Some(values)) = self.data.dense_variables.get(id as usize)
                && let Some(value) = values.get(flat)
            {
                return Ok(value.clone());
            }
            return Ok(self.get_resolved(id, indices).clone());
        }
        let indices = self.normalized_variable_indices(id, indices, span)?;
        if computed != ComputedVariable::None {
            return self.computed_value(computed, id, &indices, span);
        }
        Ok(self.get_resolved(id, &indices).clone())
    }

    pub(in crate::vm) fn plain_integer_load(&self, id: VariableId) -> Option<i64> {
        self.plain_integer_at(id, &[])
    }

    pub(super) fn plain_integer_at(&self, id: VariableId, indices: &[i64]) -> Option<i64> {
        match self.plain_value_at(id, indices)? {
            Value::Int(value) => Some(*value),
            Value::Text(_) | Value::Empty => None,
        }
    }

    pub(super) fn plain_value_at(&self, id: VariableId, indices: &[i64]) -> Option<&Value> {
        let layout = self.resolved_layout(id)?;
        if layout.forbidden || layout.reference || layout.computed != ComputedVariable::None {
            return None;
        }
        if layout.character {
            if indices.is_empty() {
                return None;
            }
            let indices = self
                .character_indices(id, indices, &layout.dimensions, Span::default())
                .ok()?;
            return Some(self.get_resolved(id, &indices));
        }
        let flat = flatten_index(&layout.dimensions, indices)?;
        if self.data.reference_storage_bindings.is_empty()
            && let Some(Some(values)) = self.data.dense_variables.get(id as usize)
            && let Some(value) = values.get(flat)
        {
            return Some(value);
        }
        Some(self.get_resolved(id, indices))
    }

    pub(in crate::vm) fn normalize_variable_indices(
        &self,
        id: VariableId,
        indices: &[i64],
        span: Span,
    ) -> Result<Vec<i64>, VmEvent> {
        self.normalized_variable_indices(id, indices, span)
            .map(SmallVec::into_vec)
    }

    fn normalized_variable_indices(
        &self,
        id: VariableId,
        indices: &[i64],
        span: Span,
    ) -> Result<SmallVec<[i64; 4]>, VmEvent> {
        let Some(layout) = self.resolved_layout(id) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if !layout.character {
            return Ok(SmallVec::from_slice(indices));
        }
        self.character_indices(id, indices, &layout.dimensions, span)
    }

    fn character_indices(
        &self,
        id: VariableId,
        indices: &[i64],
        dimensions: &[u32],
        span: Span,
    ) -> Result<SmallVec<[i64; 4]>, VmEvent> {
        let rank = dimensions.len();
        let resolved = match indices.len() {
            length if length <= rank => {
                let mut resolved = SmallVec::with_capacity(rank + 1);
                resolved.push(self.target_slot());
                resolved.extend_from_slice(indices);
                resolved.resize(rank + 1, 0);
                resolved
            }
            length if length == rank + 1 => SmallVec::from_slice(indices),
            _ => {
                return Err(self.indexed_fault(
                    "E_INDEX_COUNT",
                    "character variable has an invalid number of indices",
                    span,
                    id,
                    indices,
                ));
            }
        };
        if resolved[0] < 0 || resolved[0] >= i64::from(self.data.character_count) {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "character index is out of range",
                span,
                id,
                &resolved,
            ));
        }
        if resolved[1..]
            .iter()
            .zip(dimensions)
            .any(|(&index, &length)| index < 0 || index >= i64::from(length))
        {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "character variable array index is out of range",
                span,
                id,
                &resolved,
            ));
        }
        Ok(resolved)
    }

    pub(in crate::vm) fn computed_value(
        &mut self,
        computed: ComputedVariable,
        id: VariableId,
        indices: &[i64],
        span: Span,
    ) -> Result<Value, VmEvent> {
        let value = match computed {
            ComputedVariable::None => self.get(id, indices).clone(),
            ComputedVariable::Random => {
                let compatibility = self.program.project_config.runtime_flag("CompatiRAND");
                if compatibility && indices.is_empty() {
                    return Ok(Value::Int(0));
                }
                if indices.len() != 1 {
                    return Err(self.fault("E_INDEX_COUNT", "RAND requires one argument", span));
                }
                let Some(value) = (if compatibility {
                    if indices[0] == 0 {
                        return Ok(Value::Int(0));
                    }
                    let bound = if indices[0] == i64::MIN {
                        i64::MIN
                    } else {
                        indices[0].abs()
                    };
                    self.data
                        .rng
                        .next_int(32_768)
                        .map(|value| value.wrapping_rem(bound))
                } else {
                    self.data.rng.next_int(indices[0])
                }) else {
                    return Err(self.fault(
                        "E_INDEX_RANGE",
                        "RAND upper bound must be positive",
                        span,
                    ));
                };
                Value::Int(value)
            }
            ComputedVariable::CharacterCount => Value::Int(i64::from(self.data.character_count)),
            ComputedVariable::LastLoadText
            | ComputedVariable::LastLoadVersion
            | ComputedVariable::LastLoadNo => self.get(id, indices).clone(),
            ComputedVariable::LineCount => {
                Value::Int(self.output.projected_line_count(self.line_count))
            }
            ComputedVariable::IsTimeout => Value::Int(i64::from(self.is_timeout)),
            ComputedVariable::IntMax => Value::Int(i64::MAX),
            ComputedVariable::IntMin => Value::Int(i64::MIN),
            ComputedVariable::RuntimeVersion => Value::String(env!("CARGO_PKG_VERSION").to_owned()),
            ComputedVariable::SourceFile => Value::String(
                self.program
                    .sources
                    .get(span.source as usize)
                    .cloned()
                    .unwrap_or_default(),
            ),
            ComputedVariable::Function => Value::String(
                self.current_function
                    .and_then(|function| self.program.function(function))
                    .map(|function| {
                        if function.source_name.is_empty() {
                            function.name.clone()
                        } else {
                            function.source_name.clone()
                        }
                    })
                    .unwrap_or_default(),
            ),
            ComputedVariable::SourceLine => Value::Int(i64::from(span.line)),
        };
        Ok(value)
    }

    pub(in crate::vm) fn resolve_mutable_array_slice_values(
        &mut self,
        variable: VariableId,
        prefix: Vec<i64>,
        command: &str,
        span: Span,
    ) -> Result<ArraySliceTarget, VmEvent> {
        let id = self.resolve_reference_checked(variable, span)?;
        let Some(layout) = self.resolved_layout(id) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.constant {
            return Err(self.fault("E_CONST_WRITE", "cannot mutate a CONST array", span));
        }
        if layout.dimensions.len() != 1 {
            return Err(self.fault(
                "E_ARRAY_DIMENSIONS",
                &format!("{command} requires a one-dimensional array"),
                span,
            ));
        }
        if layout.character {
            if prefix.len() != 1 {
                return Err(self.fault(
                    "E_ARRAY_TARGET",
                    &format!("{command} requires one character index"),
                    span,
                ));
            }
            let slot = prefix[0];
            if slot < 0 || slot >= i64::from(self.data.character_count) {
                return Err(self.fault(
                    "E_CHARACTER_RANGE",
                    &format!("{command} character index is out of range"),
                    span,
                ));
            }
        } else if !prefix.is_empty() {
            return Err(self.fault(
                "E_ARRAY_TARGET",
                &format!("{command} target must not have indices"),
                span,
            ));
        }
        let length = layout.dimensions[0] as usize;
        self.mark_dense_dirty(id);
        Ok(ArraySliceTarget {
            variable: id,
            prefix,
            length,
        })
    }

    pub(in crate::vm) fn resolve_mutable_array_slice_target(
        &mut self,
        variable: VariableId,
        values: &[Value],
        command: &str,
        span: Span,
    ) -> Result<ArraySliceTarget, VmEvent> {
        let id = self.resolve_reference_checked(variable, span)?;
        let Some(layout) = self.resolved_layout(id) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden || layout.constant || layout.dimensions.len() != 1 {
            return self.resolve_mutable_array_slice_values(variable, Vec::new(), command, span);
        }
        let (id, indices) = self.evaluate_target_indices(id, values, span)?;
        let prefix = if layout.character {
            if values.len() > layout.dimensions.len() + 1 {
                self.normalize_variable_indices(id, &indices, span)?;
            }
            let slot = if values.len() > layout.dimensions.len() {
                indices[0]
            } else {
                self.target_slot()
            };
            vec![slot]
        } else {
            Vec::new()
        };
        self.resolve_mutable_array_slice_values(variable, prefix, command, span)
    }

    pub(in crate::vm) fn checked_write_indices(
        &self,
        variable: VariableId,
        indices: &[i64],
        span: Span,
    ) -> Result<(VariableId, Vec<i64>), VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout_variable = self.reference_storage_layout(variable);
        let Some(layout) = self.program.variable_layouts.get(layout_variable as usize) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.constant {
            return Err(self.fault("E_CONST_WRITE", "cannot assign to a CONST variable", span));
        }
        let indices = if layout.character {
            self.normalize_variable_indices(variable, indices, span)?
        } else {
            indices.to_vec()
        };
        if indices.iter().any(|index| *index < 0) {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is negative",
                span,
                variable,
                &indices,
            ));
        }
        if !layout.character && flatten_index(&layout.dimensions, &indices).is_none() {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is out of range",
                span,
                variable,
                &indices,
            ));
        }
        Ok((variable, indices))
    }

    pub(in crate::vm) fn set_checked(
        &mut self,
        id: VariableId,
        indices: Vec<i64>,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (id, indices) = self.checked_write_indices(id, &indices, span)?;
        self.set_checked_resolved(id, indices, value, span)
    }

    pub(in crate::vm) fn set_checked_resolved(
        &mut self,
        id: VariableId,
        indices: Vec<i64>,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(layout) = self.resolved_layout(id) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.constant {
            return Err(self.fault("E_CONST_WRITE", "cannot assign to a CONST variable", span));
        }
        if indices.iter().any(|index| *index < 0) {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is negative",
                span,
                id,
                &indices,
            ));
        }
        if !layout.character && flatten_index(&layout.dimensions, &indices).is_none() {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is out of range",
                span,
                id,
                &indices,
            ));
        }
        let type_matches = matches!(
            (layout.value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        );
        if !type_matches {
            return Err(self.fault(
                "E_ASSIGN_TYPE",
                "assignment value does not match variable type",
                span,
            ));
        }
        self.set_internal_resolved(id, indices, value);
        Ok(())
    }

    pub(in crate::vm) fn fill_sparse_array(
        &mut self,
        id: VariableId,
        layout: &brera_core::VariableLayout,
        value: &Value,
    ) -> bool {
        if layout.character
            || layout.reference
            || !matches!(layout.dimensions.as_slice(), [length] if *length as usize >= SPARSE_FIRST_NONDEFAULT_LIMIT)
            || self.data.frame_dense_lengths[id as usize].is_some()
            || self.data.dense_variables[id as usize].is_some()
            || self.reference_storage_binding(id).is_some()
            || *value == default_value(layout)
        {
            return false;
        }
        self.clear_array_storage(id, layout, None);
        self.data
            .sparse_defaults
            .insert(id, Vec::new(), layout.dimensions.clone(), value.clone());
        true
    }

    pub(in crate::vm) fn varset(
        &mut self,
        id: VariableId,
        indices: Vec<i64>,
        value: Value,
        start: Option<i64>,
        end: Option<i64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let id = self.resolve_reference_checked(id, span)?;
        let Some(layout) = self.resolved_layout(id).cloned() else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.dimensions.is_empty() {
            return self.set_checked(id, indices, value, span);
        }
        if layout.constant {
            return Err(self.fault("E_CONST_WRITE", "cannot assign to a CONST variable", span));
        }
        if !matches!(
            (layout.value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            return Err(self.fault(
                "E_ASSIGN_TYPE",
                "VARSET value does not match variable type",
                span,
            ));
        }
        let lazy_default_mismatch = self
            .data
            .frame_dense_lengths
            .get(id as usize)
            .is_some_and(Option::is_some)
            && self
                .data
                .dense_variables
                .get(id as usize)
                .is_some_and(Option::is_none)
            && self
                .data
                .variables
                .get(id as usize)
                .is_some_and(|current| *current != default_value(&layout));
        if value == default_value(&layout)
            && !lazy_default_mismatch
            && self.clear_sparse_varset(id, &layout, &indices, start, end, span)?
        {
            return Ok(());
        }
        let mut prefix = Vec::new();
        if layout.character {
            let character = match indices.first().copied() {
                Some(character) => character,
                None => self
                    .resolve_variable("TARGET")
                    .map(|target| self.get(target, &[]).as_int())
                    .unwrap_or(0),
            };
            if character < 0 || character >= i64::from(self.data.character_count) {
                return Err(self.fault(
                    "E_CHARACTER_RANGE",
                    "VARSET character index is out of range",
                    span,
                ));
            }
            prefix.push(character);
        }
        if layout.dimensions.len() > 1 {
            let length = layout
                .dimensions
                .iter()
                .try_fold(1_usize, |length, dimension| {
                    length.checked_mul(*dimension as usize)
                })
                .ok_or_else(|| {
                    self.fault("E_VARIABLE_SIZE", "VARSET array size overflows usize", span)
                })?;
            for flat in 0..length {
                let mut target = prefix.clone();
                target.extend(
                    unflatten_index(&layout.dimensions, flat)
                        .expect("flat index is inside declared VARSET dimensions"),
                );
                self.set_checked(id, target, value.clone(), span)?;
            }
            return Ok(());
        }
        let size = i64::from(layout.dimensions[0]);
        let mut start = start.unwrap_or(0);
        let mut end = end.unwrap_or(size);
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        if start < 0 || end < 0 || start > size || end > size {
            return Err(self.fault("E_VARSET_RANGE", "invalid VARSET range", span));
        }
        if start == 0
            && end == size
            && !layout.character
            && self.reference_storage_binding(id).is_none()
        {
            if let Some(values) = self.data.dense_variables[id as usize].as_mut() {
                if value == default_value(&layout) {
                    self.invalidate_array_find_cache(id);
                    self.reset_dense_array(id, size as usize, &value);
                } else {
                    values.fill(value);
                    self.mark_dense_dirty(id);
                }
                return Ok(());
            }
            if self.fill_sparse_array(id, &layout, &value) {
                return Ok(());
            }
        }
        for index in start..end {
            let mut target = prefix.clone();
            target.push(index);
            self.set_checked(id, target, value.clone(), span)?;
        }
        Ok(())
    }

    pub(in crate::vm) fn clear_sparse_varset(
        &mut self,
        id: VariableId,
        layout: &brera_core::VariableLayout,
        indices: &[i64],
        start: Option<i64>,
        end: Option<i64>,
        span: Span,
    ) -> Result<bool, VmEvent> {
        if let Some(storage) = self.reference_storage_binding(id) {
            self.clear_array_find_cache();
            let Some(state) = self
                .data
                .reference_storages
                .get_mut(&storage)
                .map(LiveReferenceStorage::frame_mut)
            else {
                return Ok(false);
            };
            if state.dense.is_some() {
                return Ok(false);
            }
            let range = if layout.dimensions.len() == 1 {
                let size = i64::from(layout.dimensions[0]);
                let mut first = start.unwrap_or(0);
                let mut last = end.unwrap_or(size);
                if first > last {
                    std::mem::swap(&mut first, &mut last);
                }
                if first < 0 || last < 0 || first > size || last > size {
                    return Err(self.fault("E_VARSET_RANGE", "invalid VARSET range", span));
                }
                Some(first..last)
            } else {
                None
            };
            let full_scope = range.as_ref().is_none_or(|range| {
                range.start == 0 && range.end == i64::from(layout.dimensions[0])
            });
            if full_scope {
                state.scalar = default_value(layout);
                state.sparse_defaults.clear();
                state.sparse.clear();
            } else if state.scalar != default_value(layout) || !state.sparse_defaults.is_empty() {
                return Ok(false);
            } else if let Some(range) = range {
                state.sparse.retain(|(indices, _)| {
                    indices.first().is_none_or(|index| !range.contains(index))
                });
            }
            return Ok(true);
        }
        if self
            .data
            .dense_variables
            .get(id as usize)
            .is_some_and(Option::is_some)
        {
            return Ok(false);
        }
        self.invalidate_array_find_cache(id);

        let character = if layout.character {
            let character = indices.first().copied().unwrap_or_else(|| {
                self.resolve_variable("TARGET")
                    .map(|target| self.get(target, &[]).as_int())
                    .unwrap_or(0)
            });
            if character < 0 || character >= i64::from(self.data.character_count) {
                return Err(self.fault(
                    "E_CHARACTER_RANGE",
                    "VARSET character index is out of range",
                    span,
                ));
            }
            Some(character)
        } else {
            None
        };

        let range = if layout.dimensions.len() == 1 {
            let size = i64::from(layout.dimensions[0]);
            let mut first = start.unwrap_or(0);
            let mut last = end.unwrap_or(size);
            if first > last {
                std::mem::swap(&mut first, &mut last);
            }
            if first < 0 || last < 0 || first > size || last > size {
                return Err(self.fault("E_VARSET_RANGE", "invalid VARSET range", span));
            }
            Some(first..last)
        } else {
            None
        };

        let prefix = character;
        let full_scope = range
            .as_ref()
            .is_none_or(|range| range.start == 0 && range.end == i64::from(layout.dimensions[0]));
        if !full_scope
            && self
                .data
                .sparse_defaults
                .scope(id, prefix)
                .any(|(dimensions, _)| {
                    dimensions.first().is_some_and(|length| {
                        range
                            .as_ref()
                            .is_some_and(|range| range.start < i64::from(*length) && range.end > 0)
                    })
                })
        {
            return Ok(false);
        }
        if full_scope {
            self.data.sparse_defaults.remove_scope(id, prefix);
        }

        if let Some(character) = character {
            self.data.indexed_variables.remove_character_range(
                id,
                character,
                if full_scope { None } else { range },
            );
        } else if full_scope {
            self.data.indexed_variables.remove_variable(id);
        } else {
            let mut values = self.data.indexed_variables.remove_variable(id);
            values.retain(|key, _| {
                range
                    .as_ref()
                    .is_some_and(|range| key.first().is_none_or(|index| !range.contains(index)))
            });
            self.data.indexed_variables.replace_variable(id, values);
        }
        if self.data.indexed_variables.variable(id).is_some() {
            self.data.sparse_variable_ids.insert(id);
        } else {
            self.data.sparse_variable_ids.remove(&id);
        }
        Ok(true)
    }

    pub(in crate::vm) fn start_character_varset(
        &mut self,
        variable: VariableId,
        index: ExprCode,
        value: Option<ExprCode>,
        start: Option<ExprCode>,
        end: Option<ExprCode>,
        span: Span,
    ) -> Option<VmEvent> {
        let variable = match self.resolve_reference_checked(variable, span) {
            Ok(variable) => variable,
            Err(event) => return Some(event),
        };
        let Some(layout) = self.resolved_layout(variable) else {
            return Some(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if !layout.character
            || layout.constant
            || layout.computed != ComputedVariable::None
            || layout.dimensions.len() > 1
        {
            return Some(self.fault(
                "E_CVARSET_TARGET",
                "CVARSET requires a mutable scalar or one-dimensional character variable",
                span,
            ));
        }
        let has_start = start.is_some();
        let has_end = end.is_some();
        let has_value = value.is_some();
        self.start_values_expression(
            std::iter::once(index)
                .chain(start)
                .chain(end)
                .chain(value)
                .collect(),
            ExpressionContinuation::CharacterVarSet {
                variable,
                has_start,
                has_end,
                has_value,
            },
            span,
        )
    }

    pub(in crate::vm) fn apply_character_varset(
        &mut self,
        variable: VariableId,
        values: Vec<Value>,
        has_start: bool,
        has_end: bool,
        has_value: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        let expected = 1 + usize::from(has_start) + usize::from(has_end) + usize::from(has_value);
        if values.len() != expected {
            return Err(self.fault(
                "E_EXPR_STATE",
                "CVARSET continuation has an invalid value count",
                span,
            ));
        }
        let layout = self.program.variable_layouts[variable as usize].clone();
        let mut values = values.into_iter();
        let index = values.next().expect("validated CVARSET index");
        let inner = if layout.dimensions.is_empty() {
            None
        } else {
            let index = match index {
                Value::Int(index) => index,
                Value::Text(name) => {
                    let index = self.named_index(variable, &name, None, span)?;
                    if index < 0 {
                        return Err(self.fault(
                            "E_CVARSET_INDEX_NAME",
                            &format!("CVARSET index name is not defined: {name}"),
                            span,
                        ));
                    }
                    index
                }
                Value::Empty => 0,
            };
            if index < 0 || index >= i64::from(layout.dimensions[0]) {
                return Err(self.fault(
                    "E_CVARSET_INDEX",
                    "CVARSET element index is out of range",
                    span,
                ));
            }
            Some(index)
        };
        let mut first = if has_start {
            i64::from(values.next().expect("validated CVARSET start").as_int() as i32)
        } else {
            0
        };
        if has_start && (first < 0 || first >= i64::from(self.data.character_count)) {
            return Err(self.fault(
                "E_CVARSET_START",
                "CVARSET start slot is out of range",
                span,
            ));
        }
        let mut last = if has_end {
            i64::from(values.next().expect("validated CVARSET end").as_int() as i32)
        } else {
            i64::from(self.data.character_count)
        };
        if last < 0 || last > i64::from(self.data.character_count) {
            return Err(self.fault("E_CVARSET_END", "CVARSET end slot is out of range", span));
        }
        if first > last {
            std::mem::swap(&mut first, &mut last);
        }
        let value = if has_value {
            values.next().expect("validated CVARSET value")
        } else {
            default_value(&layout)
        };
        if !matches!(
            (layout.value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            return Err(self.fault(
                "E_CVARSET_VALUE_TYPE",
                "CVARSET value type does not match its variable",
                span,
            ));
        }
        for slot in first..last {
            let mut indices = vec![slot];
            if let Some(index) = inner {
                indices.push(index);
            }
            self.set_checked(variable, indices, value.clone(), span)?;
        }
        Ok(())
    }

    pub(in crate::vm) fn set_internal(&mut self, id: VariableId, indices: Vec<i64>, value: Value) {
        let id = self.resolve_reference(id).unwrap_or(id);
        self.set_internal_resolved(id, indices, value);
    }

    pub(in crate::vm) fn set_internal_resolved(
        &mut self,
        id: VariableId,
        mut indices: Vec<i64>,
        value: Value,
    ) {
        if !self.data.reference_storage_bindings.is_empty()
            && let Some(storage) = self.data.reference_storage_bindings.get(&id).copied()
        {
            self.set_reference_storage(storage, indices, value);
            return;
        }
        self.invalidate_array_find_cell(id, &indices, &value);
        if self
            .data
            .frame_dense_lengths
            .get(id as usize)
            .is_some_and(Option::is_some)
            && self
                .data
                .dense_variables
                .get(id as usize)
                .is_some_and(Option::is_none)
        {
            if let Some(layout) = self.program.variable_layouts.get(id as usize) {
                if !layout.dimensions.is_empty()
                    && flatten_index(&layout.dimensions, &indices).is_none()
                {
                    return;
                }
                if !layout.character && indices.len() < layout.dimensions.len() {
                    indices.resize(layout.dimensions.len(), 0);
                }
            }
            self.materialize_dense_for_write(id, &indices, &value);
        }
        self.variable_store_mut().set(id, indices, value);
    }

    pub(super) fn variable_store_mut(&mut self) -> VariableStoreMut<'_> {
        VariableStoreMut::new(
            &self.program.variable_layouts,
            &mut self.data.variables,
            &mut self.data.dense_variables,
            &mut self.data.dense_dirty,
            &mut self.data.dense_dirty_indices,
            &mut self.data.indexed_variables,
            &mut self.data.sparse_variable_ids,
            &mut self.data.sparse_defaults,
        )
    }

    fn invalidate_reference_storage_caches(&mut self, storage: u64) {
        let aliases = self
            .data
            .reference_storage_bindings
            .iter()
            .filter_map(|(variable, binding)| (*binding == storage).then_some(*variable))
            .collect::<Vec<_>>();
        for variable in aliases {
            self.invalidate_array_find_cache(variable);
        }
        if let Some(source) = self
            .data
            .reference_storages
            .get(&storage)
            .map(|stored| stored.frame.variable)
        {
            self.invalidate_array_find_cache(source);
        }
    }

    fn set_reference_storage(&mut self, storage: u64, indices: Vec<i64>, value: Value) {
        self.invalidate_reference_storage_caches(storage);
        let Some(mut stored) = self.data.reference_storages.remove(&storage) else {
            return;
        };
        let state = &mut stored.frame;
        let Some(layout) = self
            .program
            .variable_layouts
            .get(state.variable as usize)
            .cloned()
        else {
            self.data.reference_storages.insert(storage, stored);
            return;
        };
        if let Some(values) = state.dense.as_mut()
            && let Some(index) = flatten_index(&layout.dimensions, &indices)
            && let Some(slot) = values.get_mut(index)
        {
            *slot = value.clone();
            if let Some(dirty) = state.dense_dirty.as_mut()
                && let Some(flag) = dirty.get_mut(index)
                && !*flag
            {
                *flag = true;
                if let Some(indices) = state.dense_dirty_indices.as_mut() {
                    indices.push(index);
                }
            }
        } else {
            let indices = if layout.character {
                indices
            } else {
                normalized_multi_indices(&layout.dimensions, indices)
            };
            let is_default = value == self.reference_storage_default(state, &layout, &indices);
            stored.set_sparse(indices, value, is_default);
        }
        self.data.reference_storages.insert(storage, stored);
    }

    fn reference_storage_default(
        &self,
        state: &FrameVariableState,
        layout: &brera_core::VariableLayout,
        indices: &[i64],
    ) -> Value {
        Self::reference_storage_default_value(state, layout, indices).clone()
    }

    fn materialize_dense_for_write(&mut self, id: VariableId, indices: &[i64], value: &Value) {
        let Some(length) = self
            .data
            .frame_dense_lengths
            .get(id as usize)
            .copied()
            .flatten()
        else {
            return;
        };
        let Some(layout) = self.resolved_layout(id) else {
            return;
        };
        if layout.dimensions.is_empty()
            || !matches!(
                (layout.value_type, value),
                (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
            )
            || flatten_index(&layout.dimensions, indices).is_none()
        {
            return;
        }
        let default = self
            .data
            .variables
            .get(id as usize)
            .filter(|value| match layout.value_type {
                ValueType::Integer => matches!(value, Value::Int(_)),
                ValueType::String => matches!(value, Value::Text(_)),
            })
            .cloned()
            .unwrap_or_else(|| default_value(layout));
        let effective_default = self
            .data
            .sparse_defaults
            .get(id, layout.character, indices)
            .cloned()
            .unwrap_or_else(|| default.clone());
        if value == &effective_default {
            return;
        }
        if length >= SPARSE_FIRST_LENGTH && default == default_value(layout) {
            let entries = self.data.indexed_variables.variable(id);
            let is_new_sparse_cell = entries.is_none_or(|entries| !entries.contains_key(indices));
            let sparse_count = entries.map_or(0, |entries| entries.len());
            if is_new_sparse_cell && sparse_count + 1 < SPARSE_FIRST_NONDEFAULT_LIMIT {
                return;
            }
        }
        self.materialize_dense(id);
    }

    pub(in crate::vm) fn materialize_dense(&mut self, id: VariableId) -> bool {
        if let Some(storage) = self.reference_storage_binding(id) {
            return self
                .data
                .reference_storages
                .get(&storage)
                .is_some_and(|stored| {
                    let state = &stored.frame;
                    state.dense.is_some()
                        || self
                            .data
                            .frame_dense_lengths
                            .get(state.variable as usize)
                            .is_some_and(Option::is_some)
                });
        }
        let Some(length) = self
            .data
            .frame_dense_lengths
            .get(id as usize)
            .copied()
            .flatten()
        else {
            return false;
        };
        if self
            .data
            .dense_variables
            .get(id as usize)
            .is_some_and(Option::is_some)
        {
            return true;
        }
        let Some(layout) = self.program.variable_layouts.get(id as usize) else {
            return false;
        };
        if layout.dimensions.is_empty() {
            return false;
        }
        if self
            .data
            .indexed_variables
            .variable(id)
            .is_some_and(|entries| {
                entries
                    .keys()
                    .any(|indices| flatten_index(&layout.dimensions, indices).is_none())
            })
        {
            return false;
        }
        let default = self
            .data
            .variables
            .get(id as usize)
            .filter(|value| match layout.value_type {
                ValueType::Integer => matches!(value, Value::Int(_)),
                ValueType::String => matches!(value, Value::Text(_)),
            })
            .cloned()
            .unwrap_or_else(|| default_value(layout));
        let (mut values, mut dirty, mut dirty_indices) =
            self.frame_dense_spares.remove(&id).unwrap_or_default();
        values.resize(length, default.clone());
        dirty.resize(length, false);
        for index in dirty_indices.drain(..) {
            if let (Some(value), Some(flag)) = (values.get_mut(index), dirty.get_mut(index)) {
                value.clone_from(&default);
                *flag = false;
            }
        }
        if default != default_value(layout) {
            values.fill(default.clone());
            dirty.fill(true);
            dirty_indices.extend(0..length);
        }
        if !layout.character {
            let ranges = self
                .data
                .sparse_defaults
                .iter()
                .filter(|(variable, prefix, _, _)| *variable == id && prefix.is_none())
                .map(|(_, _, dimensions, value)| (dimensions.to_vec(), value.clone()))
                .collect::<Vec<_>>();
            for (dimensions, value) in ranges {
                fill_dense_default_range(
                    &mut values,
                    &mut dirty,
                    &mut dirty_indices,
                    &layout.dimensions,
                    &dimensions,
                    &value,
                    &default,
                );
            }
        }
        for (indices, value) in self
            .data
            .indexed_variables
            .variable(id)
            .into_iter()
            .flat_map(|entries| entries.iter())
        {
            let index = flatten_index(&layout.dimensions, indices)
                .expect("validated dense materialization index");
            if let Some(slot) = values.get_mut(index) {
                *slot = value.clone();
            }
            if value != &default
                && let Some(flag) = dirty.get_mut(index)
                && !*flag
            {
                *flag = true;
                dirty_indices.push(index);
            }
        }
        dirty_indices.sort_unstable();
        self.data.indexed_variables.remove_variable(id);
        self.data.sparse_variable_ids.remove(&id);
        if let Some(slot) = self.data.dense_variables.get_mut(id as usize) {
            *slot = Some(values);
        }
        if let Some(slot) = self.data.dense_dirty.get_mut(id as usize) {
            *slot = Some(dirty);
        }
        if let Some(slot) = self.data.dense_dirty_indices.get_mut(id as usize) {
            *slot = Some(dirty_indices);
        }
        true
    }

    pub(in crate::vm) fn mark_dense_dirty(&mut self, variable: VariableId) {
        self.invalidate_array_find_cache(variable);
        if let Some(storage) = self.reference_storage_binding(variable)
            && let Some(state) = self
                .data
                .reference_storages
                .get_mut(&storage)
                .map(|stored| &mut stored.frame)
        {
            if let Some(dirty) = state.dense_dirty.as_mut() {
                for (index, flag) in dirty.iter_mut().enumerate() {
                    if !*flag {
                        *flag = true;
                        if let Some(indices) = state.dense_dirty_indices.as_mut() {
                            indices.push(index);
                        }
                    }
                }
            }
            return;
        }
        let Some(Some(dirty)) = self.data.dense_dirty.get_mut(variable as usize) else {
            return;
        };
        for (index, flag) in dirty.iter_mut().enumerate() {
            if !*flag {
                *flag = true;
                if let Some(indices) = self
                    .data
                    .dense_dirty_indices
                    .get_mut(variable as usize)
                    .and_then(Option::as_mut)
                {
                    indices.push(index);
                }
            }
        }
    }

    pub(in crate::vm) fn invalidate_array_find_cache(&mut self, variable: VariableId) {
        if self.array_find_cache.is_empty() {
            return;
        }
        if let Some(cache) = self.array_find_cache.remove(&variable) {
            let entries = cache.entries.len();
            #[cfg(feature = "vm-profile")]
            self.profile
                .search_invalidation(variable, self.current_function, entries);
            self.array_find_cache_entries = self.array_find_cache_entries.saturating_sub(entries);
            self.array_find_cache_bytes = self.array_find_cache_bytes.saturating_sub(cache.bytes);
        }
    }

    fn invalidate_array_find_cell(&mut self, variable: VariableId, indices: &[i64], value: &Value) {
        if self.array_find_cache.is_empty() || !self.array_find_cache.contains_key(&variable) {
            return;
        }
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            self.invalidate_array_find_cache(variable);
            return;
        };
        if layout.character || layout.dimensions.len() != 1 || indices.len() > 1 {
            self.invalidate_array_find_cache(variable);
            return;
        }
        let index = indices.first().copied().unwrap_or(0);
        if index < 0 || index >= i64::from(layout.dimensions[0]) {
            return;
        }
        if self.get_resolved(variable, indices) == value {
            return;
        }
        if self
            .array_find_cache
            .get(&variable)
            .is_some_and(|cache| cache.exact_scope.is_none() && cache.entries.len() > 64)
        {
            self.invalidate_array_find_cache(variable);
            return;
        }
        let mut cache = self
            .array_find_cache
            .remove(&variable)
            .expect("cached variable");
        let previous = self.get_resolved(variable, indices);
        let mut removed = 0;
        let mut bytes = 0usize;
        if let Some(scope) = cache.exact_scope {
            if index >= scope.start && index < scope.end {
                let previous_text = array_find_candidate_text(previous);
                let value_text = array_find_candidate_text(value);
                if previous_text != value_text {
                    if let Some(text) = previous_text {
                        let key = scope.key(&text);
                        if cache.entries.get(&key) == Some(&index)
                            && let Some((key, _)) = cache.entries.remove_entry(&key)
                        {
                            removed = 1;
                            bytes = super::collection_builtin::array_find_cache_key_bytes(&key)
                                .saturating_add(std::mem::size_of::<i64>());
                        }
                    }
                    // A new match resolves a cached miss and may precede the current winner.
                    if let Some(text) = value_text
                        && let Some(found) = cache.entries.get_mut(&scope.key(&text))
                        && (*found < 0
                            || if scope.last {
                                index > *found
                            } else {
                                index < *found
                            })
                    {
                        *found = index;
                    }
                }
            }
        } else {
            cache.entries.retain(|key, result| {
                if super::collection_builtin::array_find_cell_unchanged(
                    key, *result, index, previous, value,
                ) {
                    true
                } else {
                    removed += 1;
                    bytes = bytes.saturating_add(
                        super::collection_builtin::array_find_cache_key_bytes(key)
                            .saturating_add(std::mem::size_of::<i64>()),
                    );
                    false
                }
            });
        }
        cache.bytes = cache.bytes.saturating_sub(bytes);
        if !cache.entries.is_empty() {
            self.array_find_cache.insert(variable, cache);
        }
        self.array_find_cache_entries = self.array_find_cache_entries.saturating_sub(removed);
        self.array_find_cache_bytes = self.array_find_cache_bytes.saturating_sub(bytes);
        #[cfg(feature = "vm-profile")]
        if removed != 0 {
            self.profile
                .search_invalidation(variable, self.current_function, removed);
        }
    }

    pub(in crate::vm) fn clear_dense_dirty(&mut self, variable: VariableId) {
        let Some(Some(dirty)) = self.data.dense_dirty.get_mut(variable as usize) else {
            return;
        };
        if let Some(Some(indices)) = self.data.dense_dirty_indices.get_mut(variable as usize) {
            for index in indices.drain(..) {
                if let Some(flag) = dirty.get_mut(index) {
                    *flag = false;
                }
            }
        } else {
            dirty.fill(false);
        }
    }

    pub(in crate::vm) fn reset_dense_array(
        &mut self,
        variable: VariableId,
        length: usize,
        default: &Value,
    ) -> bool {
        let id = variable as usize;
        let Some(values) = self.data.dense_variables[id].as_mut() else {
            return false;
        };
        values.resize(length, default.clone());
        let Some(dirty) = self.data.dense_dirty[id].as_mut() else {
            values.fill(default.clone());
            return true;
        };
        dirty.resize(length, false);
        let indices = &mut self.data.dense_dirty_indices[id];
        if let Some(indices) = indices {
            for index in indices.drain(..) {
                if let Some(value) = values.get_mut(index) {
                    value.clone_from(default);
                    dirty[index] = false;
                }
            }
        } else {
            // Restored arrays initially have only a dirty bitmap.
            values.fill(default.clone());
            dirty.fill(false);
            *indices = Some(Vec::new());
        }
        true
    }

    pub(in crate::vm) fn start_bind_reference(
        &mut self,
        target: VariableId,
        source: ReferenceSource,
        span: Span,
    ) -> Option<VmEvent> {
        if let Err(event) = self.reference_target_layout(target, span) {
            return Some(event);
        }
        match source {
            ReferenceSource::Variable(source) => self
                .bind_reference_variable(target, Some(source), span)
                .err(),
            ReferenceSource::Name(name) => self.start_values_expression(
                vec![name],
                ExpressionContinuation::BindReferenceName { target },
                span,
            ),
        }
    }

    pub(in crate::vm) fn reference_target_layout(
        &self,
        target: VariableId,
        span: Span,
    ) -> Result<brera_core::VariableLayout, VmEvent> {
        let Some(target_layout) = self.program.variable_layouts.get(target as usize).cloned()
        else {
            return Err(self.fault("E_REFERENCE_TARGET", "invalid reference alias", span));
        };
        if !target_layout.reference {
            return Err(self.fault(
                "E_REFERENCE_TARGET",
                "reference destination was not declared with REF",
                span,
            ));
        }
        Ok(target_layout)
    }

    pub(in crate::vm) fn bind_reference_variable(
        &mut self,
        target: VariableId,
        source: Option<VariableId>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let target_layout = self.reference_target_layout(target, span)?;
        self.invalidate_array_find_cache(target);
        let source = source.and_then(|source| self.resolve_reference(source));
        let source_storage = source.and_then(|source| self.reference_storage_binding(source));
        let source_layout_variable = source.and_then(|source| {
            source_storage
                .and_then(|storage| self.data.reference_storages.get(&storage))
                .map(|stored| stored.frame.variable)
                .or(Some(source))
        });
        let valid = source_layout_variable
            .and_then(|source| {
                self.program
                    .variable_layouts
                    .get(source as usize)
                    .map(|layout| (source, layout))
            })
            .filter(|(source, layout)| {
                !layout.character
                    && !layout.constant
                    && layout.computed == ComputedVariable::None
                    && !layout.dimensions.is_empty()
                    && target_layout.value_type == layout.value_type
                    && target_layout.dimensions.len() == layout.dimensions.len()
                    && (self.is_local_variable(target) || !self.is_local_variable(*source))
            })
            .map(|(source, _)| source);
        if let Some(source) = valid {
            self.invalidate_array_find_cache(source);
            if let Some(storage) = source_storage
                && let Some(source) = self
                    .data
                    .reference_storages
                    .get(&storage)
                    .map(|stored| stored.frame.variable)
            {
                self.invalidate_array_find_cache(source);
            }
            self.data.reference_bindings.insert(target, source);
            if let Some(storage) = source_storage {
                self.data.reference_storage_bindings.insert(target, storage);
            } else {
                self.data.reference_storage_bindings.remove(&target);
            }
            self.set_return_results(vec![Value::Int(1)]);
        } else {
            self.data.reference_bindings.remove(&target);
            self.data.reference_storage_bindings.remove(&target);
            self.set_return_results(vec![Value::Int(0)]);
        }
        Ok(())
    }

    pub(in crate::vm) fn is_local_variable(&self, variable: VariableId) -> bool {
        self.program
            .functions
            .iter()
            .any(|function| function.local_variables.contains(&variable))
    }

    pub(in crate::vm) fn write_variable_size(
        &mut self,
        variable: VariableId,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let dimensions = self
            .resolved_layout(variable)
            .filter(|layout| !layout.forbidden && !layout.dimensions.is_empty())
            .map(|layout| layout.dimensions.clone())
            .ok_or_else(|| {
                self.fault(
                    "E_VARSIZE_ARRAY",
                    "VARSIZE command requires an array variable",
                    span,
                )
            })?;
        if self
            .resolved_layout(variable)
            .is_some_and(|layout| layout.computed == ComputedVariable::Random)
        {
            return Err(self.fault(
                "E_VARSIZE_ARRAY",
                "VARSIZE cannot query the RAND pseudo variable",
                span,
            ));
        }
        let result = self
            .variable_ids
            .get("RESULT")
            .copied()
            .ok_or_else(|| self.fault("E_VARSIZE_RESULT", "RESULT is unavailable", span))?;
        for (index, size) in dimensions.into_iter().enumerate() {
            self.set_checked(
                result,
                vec![index as i64],
                Value::Int(i64::from(size)),
                span,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumeration_upper_matches_bounded_dotnet_case_controls() {
        assert_eq!(enumeration_upper("ᾀᾳſıßﬀ"), "ᾈᾼSIßﬀ");
    }

    #[test]
    fn sparse_reference_index_tracks_deletions_and_reinsertions() {
        let frame = FrameVariableState {
            variable: 0,
            scalar: Value::Empty,
            dense: None,
            dense_dirty: None,
            dense_dirty_indices: None,
            sparse: Vec::new(),
            sparse_defaults: Vec::new(),
            reference: None,
            reference_storage: None,
            storage: None,
        };
        let mut storage = LiveReferenceStorage::new(frame);
        let mut expected = Vec::<(Vec<i64>, Value)>::new();
        for i in 0..600 {
            let key = vec![i];
            storage.set_sparse(key.clone(), Value::Int(i + 1), false);
            expected.push((key, Value::Int(i + 1)));
        }
        let mut random = 1_u64;
        for step in 0..10_000 {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let key = vec![(random % 900) as i64];
            let position = expected.iter().position(|(saved, _)| saved == &key);
            let is_default = step % 3 != 0;
            let value = if is_default {
                Value::Int(0)
            } else {
                Value::Int(step + 1)
            };
            storage.set_sparse(key.clone(), value.clone(), is_default);
            match (position, is_default) {
                (Some(index), true) => {
                    expected.remove(index);
                }
                (Some(index), false) => expected[index].1 = value,
                (None, false) => expected.push((key.clone(), value)),
                (None, true) => {}
            }
            assert_eq!(storage.frame.sparse, expected);
            assert_eq!(
                storage.position(&key, true),
                expected.iter().position(|(saved, _)| saved == &key)
            );
            if step % 379 == 0 {
                storage.frame_mut();
            }
        }
    }
}
