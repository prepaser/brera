use std::{borrow::Cow, cell::OnceCell, collections::HashSet, mem::size_of};

use super::persistence::{
    MAX_SNAPSHOT_MAP_BYTES, MAX_SNAPSHOT_MAP_ENTRIES, MAX_SNAPSHOT_STRING_MAPS,
};
use super::*;
use brera_core::EraString;

const MAX_ARRAY_FIND_CACHE_ENTRIES: usize = 4_096;
const MAX_ARRAY_FIND_CACHE_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_ARRAY_FIND_CACHE_KEY_BYTES: usize = 64 * 1024;

pub(super) fn collect_receiver_generations(
    sink: &ExpressionSink,
    maps: &mut HashSet<u64>,
    tables: &mut HashSet<u64>,
) {
    let mut map = |generation: Option<u64>| {
        if let Some(generation) = generation {
            maps.insert(generation);
        }
    };
    let mut table = |generation: Option<u64>| {
        if let Some(generation) = generation {
            tables.insert(generation);
        }
    };
    match sink {
        ExpressionSink::BuiltinArgument {
            map_set_generation,
            data_table_generation,
            ..
        } => {
            map(*map_set_generation);
            table(*data_table_generation);
        }
        ExpressionSink::MapGetKeysOutput { generation, .. }
        | ExpressionSink::MapGetKeysIndex { generation, .. } => map(*generation),
        ExpressionSink::DataTableSelectFilter { generation, .. }
        | ExpressionSink::DataTableSelectSort { generation, .. }
        | ExpressionSink::DataTableRowWriteId { generation, .. }
        | ExpressionSink::DataTableRowWriteReserved { generation, .. }
        | ExpressionSink::DataTableRowWriteCount { generation, .. }
        | ExpressionSink::DataTableRowPairsId { generation, .. }
        | ExpressionSink::DataTableRowPairsReserved { generation, .. }
        | ExpressionSink::DataTableRowRemoveName { generation, .. }
        | ExpressionSink::DataTableRowRemoveCount { generation, .. }
        | ExpressionSink::DataTableToXmlName { generation, .. }
        | ExpressionSink::DataTableToXmlIndex { generation, .. } => table(*generation),
        ExpressionSink::DataTableRowPairName { state }
        | ExpressionSink::DataTableRowPairValue { state, .. } => table(state.generation),
        ExpressionSink::BuiltinGraphicsGuard { sink, .. } => {
            collect_receiver_generations(sink, maps, tables);
        }
        _ => {}
    }
}

pub(super) fn collect_data_table_row_captures(sink: &ExpressionSink, captures: &mut HashSet<u64>) {
    match sink {
        ExpressionSink::DataTableCellSetValue { row_capture, .. } => {
            captures.insert(*row_capture);
        }
        ExpressionSink::DataTableRowWriteCount { row_capture, .. } => {
            captures.extend(row_capture);
        }
        ExpressionSink::DataTableRowPairName { state }
        | ExpressionSink::DataTableRowPairValue { state, .. } => {
            captures.extend(state.row_capture);
        }
        ExpressionSink::BuiltinGraphicsGuard { sink, .. } => {
            collect_data_table_row_captures(sink, captures);
        }
        _ => {}
    }
}

fn collect_sprite_generations(sink: &ExpressionSink, generations: &mut HashSet<u64>) {
    match sink {
        ExpressionSink::BuiltinArgument {
            sprite_identity,
            selected_sprite_identity,
            ..
        } => {
            generations.extend(
                sprite_identity
                    .iter()
                    .chain(selected_sprite_identity)
                    .copied(),
            );
        }
        ExpressionSink::BuiltinColorMatrix {
            sprite_identity, ..
        } => generations.extend(sprite_identity),
        ExpressionSink::StatementGraphicsArgument { state }
        | ExpressionSink::StatementGraphicsGuard { state, .. } => {
            generations.extend(
                state
                    .sprite_identity
                    .iter()
                    .chain(&state.selected_sprite_identity)
                    .copied(),
            );
        }
        ExpressionSink::BuiltinGraphicsGuard { sink, .. } => {
            collect_sprite_generations(sink, generations);
        }
        _ => {}
    }
}

pub(in crate::vm) fn array_find_cache_key_bytes(key: &ArrayFindCacheKey) -> usize {
    size_of::<ArrayFindCacheKey>()
        .saturating_add(key.prefix.capacity().saturating_mul(size_of::<i64>()))
        .saturating_add(match &key.comparison {
            ArrayFindComparison::Integer(_) => 0,
            ArrayFindComparison::String(value) => value.utf16_len().saturating_mul(4),
        })
}

impl ArrayFindCacheKey {
    fn exact_scope(&self) -> Option<ExactSearchScope> {
        let ArrayFindComparison::String(EraString::Utf8(pattern)) = &self.comparison else {
            return None;
        };
        if !self.complete
            || !self.prefix.is_empty()
            || pattern
                .chars()
                .any(|ch| ch as u32 > 0xffff || regex_meta(ch))
        {
            return None;
        }
        Some(ExactSearchScope {
            start: self.start,
            end: self.end,
            last: self.last,
        })
    }
}

impl ExactSearchScope {
    pub(super) fn key(self, text: &str) -> ArrayFindCacheKey {
        ArrayFindCacheKey {
            prefix: Vec::new(),
            start: self.start,
            end: self.end,
            last: self.last,
            complete: true,
            comparison: ArrayFindComparison::String(EraString::Utf8(text.to_owned())),
        }
    }
}

pub(super) fn array_find_cell_unchanged(
    key: &ArrayFindCacheKey,
    result: i64,
    index: i64,
    previous: &Value,
    value: &Value,
) -> bool {
    if index < key.start || index >= key.end {
        return true;
    }
    if result >= 0
        && if key.last {
            index < result
        } else {
            index > result
        }
    {
        return true;
    }
    let (ArrayFindComparison::String(EraString::Utf8(pattern)), true) =
        (&key.comparison, key.complete)
    else {
        return false;
    };
    if pattern.chars().any(|ch| ch as u32 > 0xffff) {
        return false;
    }
    fn text(value: &Value) -> Option<&str> {
        match value {
            Value::Text(EraString::Utf8(text)) => Some(text.as_str()),
            Value::Empty => Some(""),
            _ => None,
        }
    }
    let (Some(previous), Some(value)) = (text(previous), text(value)) else {
        return false;
    };
    let Some(expected) = literal_regex(Cow::Borrowed(pattern)) else {
        return false;
    };
    (previous == expected.as_ref()) == (value == expected.as_ref())
}

impl Vm {
    pub(super) fn begin_active_receiver_context(&mut self) {
        self.active_receiver_generations
            .push((HashSet::new(), HashSet::new()));
        self.active_sprite_generations.push(HashSet::new());
        self.active_xml_arena_bytes.push(Some(0));
        self.active_data_table_row_captures.push(HashSet::new());
    }

    pub(super) fn refresh_active_receiver_context(&mut self, machine: &ExpressionMachine) {
        let Some((maps, tables)) = self.active_receiver_generations.last_mut() else {
            return;
        };
        maps.clear();
        tables.clear();
        for frame in &machine.frames {
            collect_receiver_generations(&frame.sink, maps, tables);
        }
        if let Some(generations) = self.active_sprite_generations.last_mut() {
            generations.clear();
            for frame in &machine.frames {
                collect_sprite_generations(&frame.sink, generations);
            }
        }
        if let Some(bytes) = self.active_xml_arena_bytes.last_mut() {
            *bytes = machine.xml_retained_bytes();
        }
        self.refresh_active_row_capture_context(Some(machine));
    }

    pub(super) fn end_active_receiver_context(&mut self) {
        self.active_receiver_generations.pop();
        self.active_sprite_generations.pop();
        self.active_xml_arena_bytes.pop();
        self.active_data_table_row_captures.pop();
    }

    pub(super) fn live_active_xml_arena_bytes(&self) -> Option<usize> {
        self.active_xml_arena_bytes
            .iter()
            .try_fold(0_usize, |total, bytes| total.checked_add((*bytes)?))
    }

    pub(super) fn refresh_active_row_capture_context(
        &mut self,
        machine: Option<&ExpressionMachine>,
    ) {
        let Some(captures) = self.active_data_table_row_captures.last_mut() else {
            return;
        };
        captures.clear();
        if let Some(machine) = machine {
            for frame in &machine.frames {
                collect_data_table_row_captures(&frame.sink, captures);
            }
        }
    }

    pub(super) fn prune_data_table_row_captures(&mut self) {
        if self.data_table_row_captures.is_empty() {
            self.next_data_table_row_capture = 0;
            return;
        }
        let mut referenced = HashSet::new();
        for frame in self
            .pending_expressions
            .iter()
            .flat_map(|pending| &pending.machine().frames)
        {
            collect_data_table_row_captures(&frame.sink, &mut referenced);
        }
        for captures in &self.active_data_table_row_captures {
            referenced.extend(captures);
        }
        let count = self.data_table_row_captures.len();
        self.data_table_row_captures
            .retain(|token, _| referenced.contains(token));
        if self.data_table_row_captures.len() != count {
            self.data_table_sibling_cache = None;
        }
        if self.data_table_row_captures.is_empty() {
            self.next_data_table_row_capture = 0;
        }
    }

    pub(super) fn sprite_generation_references(&self) -> Vec<u64> {
        let mut generations = HashSet::new();
        for pending in &self.pending_expressions {
            for frame in &pending.machine().frames {
                collect_sprite_generations(&frame.sink, &mut generations);
            }
        }
        for active in &self.active_sprite_generations {
            generations.extend(active);
        }
        generations.extend(self.pending_sprite_generation);
        if let Some(HostRequest::Graphics {
            sprite_identity,
            selected_sprite_identity,
            ..
        }) = self.host_wait.as_ref().map(|wait| &wait.request)
        {
            generations.extend(
                sprite_identity
                    .iter()
                    .chain(selected_sprite_identity)
                    .copied(),
            );
        }
        generations.remove(&0);
        let mut generations = generations.into_iter().collect::<Vec<_>>();
        generations.sort_unstable();
        generations
    }

    pub(super) fn receiver_generation_references(&self) -> (HashSet<u64>, HashSet<u64>) {
        let mut maps = HashSet::new();
        let mut tables = HashSet::new();
        tables.extend(
            self.data_table_row_captures
                .values()
                .map(|capture| capture.generation),
        );
        for pending in &self.pending_expressions {
            for frame in &pending.machine().frames {
                collect_receiver_generations(&frame.sink, &mut maps, &mut tables);
            }
        }
        if let Some(HostContinuation::ExpressionDataTableRowAdd {
            generation: Some(generation),
            ..
        }) = self.host_wait.as_ref().map(|wait| &wait.continuation)
        {
            tables.insert(*generation);
        }
        for (active_maps, active_tables) in &self.active_receiver_generations {
            maps.extend(active_maps.iter().copied());
            tables.extend(active_tables.iter().copied());
        }
        (maps, tables)
    }

    pub(super) fn prune_retired_receivers(&mut self) {
        if self.data.retired_string_maps.is_empty() && self.data.retired_data_tables.is_empty() {
            return;
        }
        let (maps, tables) = self.receiver_generation_references();
        let previous_maps = self.data.retired_string_maps.len();
        self.data
            .retired_string_maps
            .retain(|generation, _| maps.contains(generation));
        if previous_maps != self.data.retired_string_maps.len() {
            self.map_allocation = None;
        }
        let mut removed_tables = HashSet::new();
        self.data.retired_data_tables.retain(|generation, _| {
            if tables.contains(generation) {
                true
            } else {
                removed_tables.insert(*generation);
                false
            }
        });
        if !removed_tables.is_empty() {
            self.data_table_sibling_cache = None;
            let is_removed =
                |generation: Option<u64>| generation.is_some_and(|id| removed_tables.contains(&id));
            if self
                .data_table_index_cache
                .as_ref()
                .is_some_and(|(_, generation, _)| is_removed(*generation))
            {
                self.data_table_index_cache = None;
            }
            self.data_table_index_cache_lru
                .retain(|(_, generation, _)| !is_removed(*generation));
            if self
                .data_table_append_allocation
                .as_ref()
                .is_some_and(|(_, generation, _)| is_removed(*generation))
            {
                self.data_table_append_allocation = None;
            }
            self.data_table_append_allocation_lru
                .retain(|(_, generation, _)| !is_removed(*generation));
        }
    }

    fn cache_array_find_result(
        &mut self,
        variable: VariableId,
        key: ArrayFindCacheKey,
        result: i64,
    ) {
        let entry_bytes = array_find_cache_key_bytes(&key).saturating_add(size_of::<i64>());
        if entry_bytes > MAX_ARRAY_FIND_CACHE_KEY_BYTES {
            #[cfg(feature = "vm-profile")]
            self.profile.search_oversized_key();
            return;
        }
        if self.array_find_cache_entries >= MAX_ARRAY_FIND_CACHE_ENTRIES
            || self.array_find_cache_bytes.saturating_add(entry_bytes) > MAX_ARRAY_FIND_CACHE_BYTES
        {
            #[cfg(feature = "vm-profile")]
            self.profile
                .search_capacity(self.array_find_cache_entries, self.array_find_cache_bytes);
            self.reset_array_find_cache();
        }
        let cache = self.array_find_cache.entry(variable).or_default();
        let scope = key.exact_scope();
        if cache.entries.is_empty() {
            cache.exact_scope = scope;
        } else if cache.exact_scope != scope {
            cache.exact_scope = None;
        }
        let inserted = cache.entries.insert(key, result).is_none();
        if inserted {
            cache.bytes = cache.bytes.saturating_add(entry_bytes);
            self.array_find_cache_entries += 1;
            self.array_find_cache_bytes = self.array_find_cache_bytes.saturating_add(entry_bytes);
            #[cfg(feature = "vm-profile")]
            self.profile
                .search_occupancy(self.array_find_cache_entries, self.array_find_cache_bytes);
        }
    }

    fn allocate_map_generation(&mut self, name: &EraString) -> u64 {
        let generation = self.data.string_map_next_generation.max(1);
        self.data.string_map_next_generation = generation.saturating_add(1).max(1);
        self.data
            .string_map_generations
            .insert(name.clone(), generation);
        generation
    }

    pub(super) fn capture_map_generation(&mut self, name: &EraString) -> Option<u64> {
        if !self.data.string_maps.contains_key(name) {
            return None;
        }
        Some(
            self.data
                .string_map_generations
                .get(name)
                .copied()
                .unwrap_or_else(|| self.allocate_map_generation(name)),
        )
    }

    pub(super) fn replace_map_generation(&mut self, name: &EraString) {
        self.retire_map(name);
        self.allocate_map_generation(name);
    }

    fn retire_map(&mut self, name: &EraString) -> Option<u64> {
        self.map_allocation = None;
        let generation = self
            .data
            .string_map_generations
            .get(name)
            .copied()
            .or_else(|| self.capture_map_generation(name));
        let map = self.data.string_maps.shift_remove(name)?;
        self.data.string_map_generations.shift_remove(name);
        if let Some(generation) = generation {
            let (maps, _) = self.receiver_generation_references();
            if maps.contains(&generation) {
                self.data.retired_string_maps.insert(generation, map);
            }
        }
        generation
    }

    fn map_for_generation(&self, name: &EraString, generation: Option<u64>) -> Option<&StringMap> {
        match generation {
            Some(generation)
                if self.data.string_map_generations.get(name).copied() != Some(generation) =>
            {
                self.data.retired_string_maps.get(&generation)
            }
            _ => self.data.string_maps.get(name),
        }
    }

    fn map_for_generation_mut(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<&mut StringMap> {
        match generation {
            Some(generation)
                if self.data.string_map_generations.get(name).copied() != Some(generation) =>
            {
                self.data.retired_string_maps.get_mut(&generation)
            }
            _ => self.data.string_maps.get_mut(name),
        }
    }

    fn current_map_allocation(&self) -> Option<(usize, usize)> {
        self.map_allocation.or_else(|| {
            Some((
                super::persistence::string_maps_snapshot_entries_with_retired(
                    &self.data.string_maps,
                    &self.data.retired_string_maps,
                )?,
                super::persistence::string_maps_snapshot_bytes_with_retired(
                    &self.data.string_maps,
                    &self.data.retired_string_maps,
                )?,
            ))
        })
    }

    pub(super) fn eval_map_builtin(
        &mut self,
        id: u32,
        args: &[Value],
        name: &str,
        span: Span,
    ) -> Option<Result<Value, VmEvent>> {
        self.eval_map_builtin_with_generation(id, args, name, span, None)
    }

    pub(super) fn eval_map_builtin_with_generation(
        &mut self,
        id: u32,
        args: &[Value],
        name: &str,
        span: Span,
        captured_generation: Option<u64>,
    ) -> Option<Result<Value, VmEvent>> {
        if !matches!(
            id,
            builtin_id::MAP_CREATE
                | builtin_id::MAP_EXIST
                | builtin_id::MAP_RELEASE
                | builtin_id::MAP_GET
                | builtin_id::MAP_HAS
                | builtin_id::MAP_SET
                | builtin_id::MAP_REMOVE
                | builtin_id::MAP_SIZE
                | builtin_id::MAP_CLEAR
                | builtin_id::MAP_TOXML
                | builtin_id::MAP_FROMXML
        ) {
            return None;
        }
        let string = |index: usize| {
            args.get(index)
                .map_or_else(EraString::new, Value::as_era_string)
        };
        macro_rules! arity {
            ($min:expr, $max:expr) => {{
                if ($min..=$max).contains(&args.len()) {
                    Ok(())
                } else {
                    Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "{name} expects {}..={} arguments, got {}",
                            $min,
                            $max,
                            args.len()
                        ),
                        span,
                    ))
                }
            }};
        }
        if id == builtin_id::MAP_RELEASE {
            self.map_allocation = None;
        }
        Some((|| -> Result<Value, VmEvent> {
            match id {
                builtin_id::MAP_CREATE => {
                    arity!(1, 1)?;
                    let name = string(0);
                    if self.data.string_maps.contains_key(&name)
                        || self.data.string_maps.len() + self.data.retired_string_maps.len()
                            >= MAX_SNAPSHOT_STRING_MAPS
                    {
                        Ok(Value::Int(0))
                    } else {
                        let allocation = self.current_map_allocation();
                        let Some((entries, bytes)) = allocation.and_then(|(entries, bytes)| {
                            Some((
                                entries,
                                bytes.checked_add(name.utf16_len().checked_mul(2)?)?,
                            ))
                        }) else {
                            return Ok(Value::Int(0));
                        };
                        if bytes > MAX_SNAPSHOT_MAP_BYTES {
                            return Ok(Value::Int(0));
                        }
                        self.data.string_maps.insert(name.clone(), StringMap::new());
                        self.allocate_map_generation(&name);
                        self.map_allocation = Some((entries, bytes));
                        Ok(Value::Int(1))
                    }
                }
                builtin_id::MAP_EXIST => {
                    arity!(1, 1)?;
                    Ok(Value::Int(i64::from(
                        self.data.string_maps.contains_key(&string(0)),
                    )))
                }
                builtin_id::MAP_RELEASE => {
                    arity!(1, 1)?;
                    let name = string(0);
                    self.retire_map(&name);
                    Ok(Value::Int(1))
                }
                builtin_id::MAP_GET => {
                    arity!(2, 2)?;
                    let map_name = string(0);
                    Ok(Value::String(
                        self.map_for_generation(&map_name, captured_generation)
                            .and_then(|map| map.get(&string(1)))
                            .cloned()
                            .unwrap_or_default(),
                    ))
                }
                builtin_id::MAP_HAS => {
                    arity!(2, 2)?;
                    let map_name = string(0);
                    Ok(Value::Int(
                        self.map_for_generation(&map_name, captured_generation)
                            .map_or(-1, |map| i64::from(map.contains_key(&string(1)))),
                    ))
                }
                builtin_id::MAP_SET => {
                    arity!(3, 3)?;
                    let name = string(0);
                    let key = string(1);
                    let value = string(2);
                    let Some(map) = self.map_for_generation(&name, captured_generation) else {
                        return Ok(Value::Int(-1));
                    };
                    let old = map.get(&key);
                    let new_entry = usize::from(old.is_none());
                    let key_bytes = key.utf16_len().saturating_mul(2);
                    let old_bytes = old.map_or(0, |value| {
                        key_bytes.saturating_add(value.utf16_len().saturating_mul(2))
                    });
                    let allocation = self.current_map_allocation();
                    let allocation = allocation.and_then(|(entries, bytes)| {
                        Some((
                            entries.checked_add(new_entry)?,
                            bytes
                                .checked_sub(old_bytes)?
                                .checked_add(key_bytes)?
                                .checked_add(value.utf16_len().checked_mul(2)?)?,
                        ))
                    });
                    let Some((entries, bytes)) = allocation.filter(|(entries, bytes)| {
                        *entries <= MAX_SNAPSHOT_MAP_ENTRIES && *bytes <= MAX_SNAPSHOT_MAP_BYTES
                    }) else {
                        return Err(self.fault(
                            "E_MAP_LIMIT",
                            "MAP_SET exceeds the snapshot map size limit",
                            span,
                        ));
                    };
                    self.map_for_generation_mut(&name, captured_generation)
                        .expect("map existence checked")
                        .insert(key, value);
                    self.map_allocation = Some((entries, bytes));
                    Ok(Value::Int(1))
                }
                builtin_id::MAP_REMOVE => {
                    arity!(2, 2)?;
                    let name = string(0);
                    let key = string(1);
                    let Some(map) = self.map_for_generation_mut(&name, captured_generation) else {
                        return Ok(Value::Int(-1));
                    };
                    if let Some(value) = map.remove(&key) {
                        self.map_allocation = self.map_allocation.and_then(|(entries, bytes)| {
                            Some((
                                entries.checked_sub(1)?,
                                bytes.checked_sub(
                                    key.utf16_len()
                                        .checked_add(value.utf16_len())?
                                        .checked_mul(2)?,
                                )?,
                            ))
                        });
                    }
                    Ok(Value::Int(1))
                }
                builtin_id::MAP_SIZE => {
                    arity!(1, 1)?;
                    Ok(Value::Int(
                        self.data
                            .string_maps
                            .get(&string(0))
                            .map_or(-1, |map| map.len() as i64),
                    ))
                }
                builtin_id::MAP_CLEAR => {
                    arity!(1, 1)?;
                    let name = string(0);
                    let Some(map) = self.data.string_maps.get_mut(&name) else {
                        return Ok(Value::Int(-1));
                    };
                    self.map_allocation = self.map_allocation.and_then(|(entries, bytes)| {
                        let bytes = map.iter().try_fold(bytes, |bytes, (key, value)| {
                            bytes.checked_sub(
                                key.utf16_len()
                                    .checked_add(value.utf16_len())?
                                    .checked_mul(2)?,
                            )
                        })?;
                        Some((entries.checked_sub(map.len())?, bytes))
                    });
                    map.clear();
                    Ok(Value::Int(1))
                }
                builtin_id::MAP_TOXML => {
                    arity!(1, 1)?;
                    Ok(Value::String(to_xml(&self.data.string_maps, &string(0))))
                }
                builtin_id::MAP_FROMXML => {
                    arity!(2, 2)?;
                    let name = string(0);
                    if !self.data.string_maps.contains_key(&name) {
                        return Ok(Value::Int(0));
                    }
                    let xml = string(1);
                    let Some(xml) = xml.as_str() else {
                        return Err(self.fault(
                            "E_MAP_XML",
                            "MAP_FROMXML input contains invalid UTF-16",
                            span,
                        ));
                    };
                    match parse_map_xml_entries(xml) {
                        Ok(entries) => {
                            if entries.is_empty() {
                                return Ok(Value::Int(1));
                            }
                            let updates = entries
                                .into_iter()
                                .map(|(key, value)| (EraString::from(key), EraString::from(value)))
                                .collect::<IndexMap<_, _>>();
                            let map = self
                                .data
                                .string_maps
                                .get(&name)
                                .expect("map existence checked");
                            let allocation = self.current_map_allocation();
                            let allocation = allocation.and_then(|initial| {
                                updates.iter().try_fold(
                                    initial,
                                    |(entries, bytes), (key, value)| {
                                        let old = map.get(key);
                                        let key_bytes = key.utf16_len().checked_mul(2)?;
                                        let new_bytes = key_bytes
                                            .checked_add(value.utf16_len().checked_mul(2)?)?;
                                        let old_bytes = old.map_or(Some(0), |old| {
                                            key_bytes.checked_add(old.utf16_len().checked_mul(2)?)
                                        })?;
                                        Some((
                                            entries.checked_add(usize::from(old.is_none()))?,
                                            bytes.checked_sub(old_bytes)?.checked_add(new_bytes)?,
                                        ))
                                    },
                                )
                            });
                            let Some((entries, bytes)) = allocation.filter(|(entries, bytes)| {
                                *entries <= MAX_SNAPSHOT_MAP_ENTRIES
                                    && *bytes <= MAX_SNAPSHOT_MAP_BYTES
                            }) else {
                                return Err(self.fault(
                                    "E_MAP_LIMIT",
                                    "MAP_FROMXML exceeds the snapshot map size limit",
                                    span,
                                ));
                            };
                            let map = self
                                .data
                                .string_maps
                                .get_mut(&name)
                                .expect("map existence checked");
                            for (key, value) in updates {
                                map.insert(key, value);
                            }
                            self.map_allocation = Some((entries, bytes));
                            Ok(Value::Int(1))
                        }
                        Err(MapXmlError::Invalid(message)) => {
                            Err(self.fault("E_MAP_XML", &message, span))
                        }
                        Err(MapXmlError::UnsupportedDocumentType) => Err(self.fault(
                            "E_MAP_XML_DTD",
                            "MAP_FROMXML does not support XML document types or custom entities",
                            span,
                        )),
                    }
                }
                _ => unreachable!("validated MAP builtin id"),
            }
        })())
    }
    pub(super) fn start_array_aggregate(
        &mut self,
        machine: &mut ExpressionMachine,
        input: ArrayAggregateInput,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_reference_checked(input.target.variable, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.value_type != ValueType::Integer || layout.dimensions.is_empty() {
            return Err(self.fault(
                "E_ARRAY_AGGREGATE_TYPE",
                "array aggregate requires an integer array",
                span,
            ));
        }
        let length = if input.across_characters {
            let valid = if layout.dimensions.len() == 1 {
                input.target.indices.len() <= 2
            } else {
                input.target.indices.len() == layout.dimensions.len() + 1
            };
            if !layout.character || !valid {
                return Err(self.fault(
                    "E_ARRAY_AGGREGATE_TYPE",
                    "CARRAY aggregate requires every non-character index",
                    span,
                ));
            }
            i64::from(self.data.character_count)
        } else {
            let valid = if layout.character {
                if layout.dimensions.len() == 1 {
                    input.target.indices.len() <= 2
                } else {
                    input.target.indices.len() == layout.dimensions.len() + 1
                }
            } else if layout.dimensions.len() == 1 {
                input.target.indices.len() <= 1
            } else {
                input.target.indices.len() == layout.dimensions.len()
            };
            if !valid {
                return Err(self.fault(
                    "E_ARRAY_AGGREGATE_TYPE",
                    "ARRAY aggregate requires every index before the final array dimension",
                    span,
                ));
            }
            i64::from(
                *layout
                    .dimensions
                    .last()
                    .expect("array layout has a final dimension"),
            )
        };
        let request = ArrayAggregateRequest {
            operation: input.operation,
            target: input.target,
            variable,
            dimensions: layout.dimensions.clone(),
            character: layout.character,
            across_characters: input.across_characters,
            length,
            end: input.end,
        };
        if let Some(start) = input.start {
            machine.push(start, ExpressionSink::ArrayAggregateStart { request });
        } else {
            self.continue_array_aggregate_end(machine, request, 0, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_aggregate_end(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayAggregateRequest,
        start: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(end) = request.end.clone() {
            machine.push(end, ExpressionSink::ArrayAggregateEnd { request, start });
        } else {
            let end = if request.across_characters {
                i64::from(self.data.character_count)
            } else {
                request.length
            };
            self.continue_array_aggregate_indices(machine, request, start, end, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_aggregate_indices(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayAggregateRequest,
        start: i64,
        end: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(index) = request.target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::ArrayAggregateIndex {
                    request,
                    start,
                    end,
                    next: 1,
                    values: Vec::new(),
                },
            );
        } else {
            let value = self.finish_array_aggregate(&request, start, end, Vec::new(), span)?;
            machine
                .push_value(Value::Int(value))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
        Ok(())
    }

    pub(super) fn finish_array_aggregate(
        &self,
        request: &ArrayAggregateRequest,
        start: i64,
        end: i64,
        raw: Vec<i64>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        if request.across_characters {
            let length = i64::from(self.data.character_count);
            if start < 0 || start >= length || end < 0 || end > length {
                return Err(self.fault(
                    "E_ARRAY_AGGREGATE_RANGE",
                    "array aggregate range is outside the target array",
                    span,
                ));
            }
        }
        let prefix = self.array_scan_prefix_values(
            raw,
            &request.dimensions,
            request.character,
            request.across_characters,
            "array aggregate",
            span,
        )?;
        if request.across_characters
            && (start < end || !matches!(request.operation, brera_core::ArrayAggregate::Sum))
        {
            let mut indices = Vec::with_capacity(prefix.len() + 1);
            indices.push(start);
            indices.extend_from_slice(&prefix);
            self.normalize_variable_indices(request.variable, &indices, span)?;
        }
        if !request.across_characters
            && (start < 0
                || start > request.length
                || end < 0
                || end > request.length
                || (!matches!(request.operation, brera_core::ArrayAggregate::Sum)
                    && start == request.length))
        {
            return Err(self.fault(
                "E_ARRAY_AGGREGATE_RANGE",
                "array aggregate range is outside the target array",
                span,
            ));
        }
        let mut indices = prefix;
        let axis = if request.across_characters {
            indices.insert(0, start);
            0
        } else {
            indices.push(start);
            indices.len() - 1
        };
        let mut value_at = |vm: &Self, index| {
            indices[axis] = index;
            vm.get(request.variable, &indices).as_int()
        };
        Ok(match request.operation {
            brera_core::ArrayAggregate::Sum => {
                (start..end).fold(0_i64, |sum, index| sum.wrapping_add(value_at(self, index)))
            }
            brera_core::ArrayAggregate::Maximum => ((start + 1)..end)
                .fold(value_at(self, start), |value, index| {
                    value.max(value_at(self, index))
                }),
            brera_core::ArrayAggregate::Minimum => ((start + 1)..end)
                .fold(value_at(self, start), |value, index| {
                    value.min(value_at(self, index))
                }),
        })
    }

    pub(super) fn start_string_join(
        &mut self,
        machine: &mut ExpressionMachine,
        target: VariableTarget,
        delimiter: Option<ExprCode>,
        start: Option<ExprCode>,
        count: Option<ExprCode>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_reference_checked(target.variable, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if !matches!(layout.value_type, ValueType::Integer | ValueType::String)
            || layout.dimensions.is_empty()
        {
            return Err(self.fault(
                "E_STRJOIN_TARGET",
                "STRJOIN requires an integer or string array",
                span,
            ));
        }
        let request = StringJoinRequest {
            target,
            variable,
            dimensions: layout.dimensions.clone(),
            character: layout.character,
            length: i64::from(
                *layout
                    .dimensions
                    .last()
                    .expect("checked non-empty dimensions"),
            ),
            start,
            count,
        };
        if let Some(delimiter) = delimiter {
            machine.push(delimiter, ExpressionSink::StringJoinDelimiter { request });
        } else {
            self.continue_string_join_start(machine, request, ",".into(), span)?;
        }
        Ok(())
    }

    pub(super) fn continue_string_join_start(
        &mut self,
        machine: &mut ExpressionMachine,
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(start) = request.start.clone() {
            machine.push(
                start,
                ExpressionSink::StringJoinStart { request, delimiter },
            );
        } else {
            self.continue_string_join_count(machine, request, delimiter, 0, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_string_join_count(
        &mut self,
        machine: &mut ExpressionMachine,
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
        start: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(count) = request.count.clone() {
            machine.push(
                count,
                ExpressionSink::StringJoinCount {
                    request,
                    delimiter,
                    start,
                },
            );
        } else {
            let count = request.length.saturating_sub(start);
            self.continue_string_join_indices(machine, request, delimiter, start, count, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_string_join_indices(
        &mut self,
        machine: &mut ExpressionMachine,
        request: StringJoinRequest,
        delimiter: brera_core::EraString,
        start: i64,
        count: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(index) = request.target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::StringJoinIndex {
                    request,
                    delimiter,
                    start,
                    count,
                    next: 1,
                    values: Vec::new(),
                },
            );
        } else {
            let value =
                self.finish_string_join(&request, &delimiter, start, count, Vec::new(), span)?;
            machine
                .push_value(Value::String(value))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
        Ok(())
    }

    pub(super) fn validate_string_join_range(
        &self,
        length: i64,
        start: i64,
        count: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if count < 0 {
            return Err(self.fault("E_STRJOIN_COUNT", "STRJOIN count cannot be negative", span));
        }
        let Some(end) = start.checked_add(count) else {
            return Err(self.fault("E_STRJOIN_RANGE", "STRJOIN range overflows", span));
        };
        if start < 0 || start > length || end > length {
            return Err(self.fault(
                "E_STRJOIN_RANGE",
                "STRJOIN range is outside the target array",
                span,
            ));
        }
        Ok(())
    }

    pub(super) fn finish_string_join(
        &self,
        request: &StringJoinRequest,
        delimiter: &brera_core::EraString,
        start: i64,
        count: i64,
        raw: Vec<i64>,
        span: Span,
    ) -> Result<brera_core::EraString, VmEvent> {
        if count < 0 {
            return Err(self.fault("E_STRJOIN_COUNT", "STRJOIN count cannot be negative", span));
        }
        let prefix = self.array_scan_prefix_values(
            raw,
            &request.dimensions,
            request.character,
            false,
            "STRJOIN",
            span,
        )?;
        self.validate_string_join_range(request.length, start, count, span)?;
        let mut units = Vec::new();
        let mut append = |value: &brera_core::EraString| -> Result<(), VmEvent> {
            let value = value.to_utf16();
            units.try_reserve(value.len()).map_err(|_| {
                self.fault(
                    "E_STRJOIN_RANGE",
                    "STRJOIN result cannot be allocated",
                    span,
                )
            })?;
            units.extend(value);
            Ok(())
        };
        for (offset, index) in (start..start + count).enumerate() {
            if offset != 0 {
                append(delimiter)?;
            }
            let mut indices = prefix.clone();
            indices.push(index);
            let value = self.get(request.variable, &indices).as_era_string();
            append(&value)?;
        }
        Ok(brera_core::EraString::from_utf16(units))
    }

    pub(super) fn finish_map_get_keys(
        &mut self,
        name: &EraString,
        output: Option<(VariableId, Vec<i64>)>,
        do_output: Option<bool>,
        generation: Option<u64>,
        span: Span,
    ) -> Result<EraString, VmEvent> {
        let Some(map) = self.map_for_generation(name, generation) else {
            return Ok(EraString::new());
        };
        let Some(do_output) = do_output else {
            let mut units = Vec::new();
            for (index, key) in map.keys().enumerate() {
                if index != 0 {
                    units.push(b',' as u16);
                }
                units.extend(key.to_utf16());
            }
            return Ok(EraString::from_utf16(units));
        };
        if !do_output {
            return Ok(EraString::new());
        }
        let implicit = output.is_none();
        let (variable, prefix) = if let Some(output) = output {
            output
        } else {
            (
                self.resolve_variable("RESULTS")
                    .ok_or_else(|| self.fault("E_VARIABLE_ID", "RESULTS is not defined", span))?,
                Vec::new(),
            )
        };
        let target =
            self.resolve_mutable_array_slice_values(variable, prefix, "MAP_GETKEYS", span)?;
        let Some(layout) = self.resolved_layout(target.variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid MAP_GETKEYS output variable", span));
        };
        if layout.value_type != ValueType::String {
            return Err(self.fault(
                "E_MAP_GETKEYS_TARGET",
                "MAP_GETKEYS output must be a string array",
                span,
            ));
        }
        let map = self
            .map_for_generation(name, generation)
            .expect("map existence checked");
        let count = map.len();
        let keys = map.keys().take(target.length).cloned().collect::<Vec<_>>();
        for (index, key) in keys.into_iter().enumerate() {
            let mut indices = target.prefix.clone();
            indices.push(index as i64);
            self.set_internal(target.variable, indices, Value::String(key));
        }
        self.set_named_internal("RESULT", Value::Int(count as i64));
        if !implicit || target.length == 0 {
            return Ok(EraString::new());
        }
        let mut indices = target.prefix;
        indices.push(0);
        Ok(self.get(target.variable, &indices).as_era_string())
    }

    pub(super) fn start_array_count(
        &mut self,
        machine: &mut ExpressionMachine,
        input: ArrayCountInput,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_reference_checked(input.target.variable, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        let rank_valid = if input.across_characters {
            layout.character
                && if layout.dimensions.len() <= 1 {
                    input.target.indices.len() <= layout.dimensions.len() + 1
                } else {
                    input.target.indices.len() == layout.dimensions.len() + 1
                }
        } else {
            layout.dimensions.len() == 1
                && if layout.character {
                    input.target.indices.len() <= 2
                } else {
                    input.target.indices.len() <= 1
                }
        };
        let type_valid = match input.predicate {
            brera_core::ArrayPredicate::Match => true,
            brera_core::ArrayPredicate::InRange => layout.value_type == ValueType::Integer,
        };
        if (!input.across_characters && layout.dimensions.is_empty()) || !rank_valid || !type_valid
        {
            return Err(self.fault(
                "E_ARRAY_COUNT_TYPE",
                "array count target has an incompatible type or rank",
                span,
            ));
        }
        let request = ArrayCountRequest {
            predicate: input.predicate,
            target: input.target,
            variable,
            value_type: layout.value_type,
            dimensions: layout.dimensions.clone(),
            character: layout.character,
            across_characters: input.across_characters,
            length: if input.across_characters {
                i64::from(self.data.character_count)
            } else {
                i64::from(
                    *layout
                        .dimensions
                        .last()
                        .expect("array has a final dimension"),
                )
            },
            value: input.value,
            upper: input.upper,
            start: input.start,
            end: input.end,
            minimum: None,
            maximum: None,
        };
        if matches!(request.predicate, brera_core::ArrayPredicate::InRange) {
            machine.push(
                request.value.clone(),
                ExpressionSink::ArrayCountMinimum { request },
            );
        } else {
            self.continue_array_count_start(machine, request, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_count_start(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayCountRequest,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(start) = request.start.clone() {
            machine.push(start, ExpressionSink::ArrayCountStart { request });
        } else {
            self.continue_array_count_end(machine, request, 0, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_count_end(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayCountRequest,
        start: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(end) = request.end.clone() {
            machine.push(end, ExpressionSink::ArrayCountEnd { request, start });
        } else {
            let end = if request.across_characters {
                i64::from(self.data.character_count)
            } else {
                request.length
            };
            self.continue_array_count_indices(machine, request, start, end, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_count_indices(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayCountRequest,
        start: i64,
        end: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(index) = request.target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::ArrayCountIndex {
                    request,
                    start,
                    end,
                    next: 1,
                    values: Vec::new(),
                },
            );
        } else {
            self.continue_array_count_match(machine, request, start, end, Vec::new(), span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_count_match(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayCountRequest,
        start: i64,
        end: i64,
        raw: Vec<i64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        if request.across_characters {
            let length = i64::from(self.data.character_count);
            if start < 0 || start >= length || end < 0 || end > length {
                return Err(self.fault(
                    "E_ARRAY_COUNT_RANGE",
                    "array count range is outside the target array",
                    span,
                ));
            }
        }
        let prefix = self.array_scan_prefix_values(
            raw,
            &request.dimensions,
            request.character,
            request.across_characters,
            "array count",
            span,
        )?;
        if !request.across_characters
            && (start < 0 || start > request.length || end < 0 || end > request.length)
        {
            return Err(self.fault(
                "E_ARRAY_COUNT_RANGE",
                "array count range is outside the target array",
                span,
            ));
        }
        if matches!(request.predicate, brera_core::ArrayPredicate::Match) {
            machine.push(
                request.value.clone(),
                ExpressionSink::ArrayCountMatchValue {
                    request,
                    start,
                    end,
                    prefix,
                },
            );
        } else {
            let result = self.finish_array_count(&request, start, end, prefix, None, span)?;
            machine
                .push_value(Value::Int(result))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
        Ok(())
    }

    pub(super) fn finish_array_count(
        &self,
        request: &ArrayCountRequest,
        start: i64,
        end: i64,
        prefix: Vec<i64>,
        match_value: Option<Value>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        if let Some(value) = &match_value {
            let compatible = matches!(
                (request.value_type, value),
                (ValueType::Integer, Value::Int(_))
                    | (ValueType::String, Value::Text(_) | Value::Empty)
            );
            if !compatible {
                return Err(self.fault(
                    "E_ARRAY_COUNT_TYPE",
                    "MATCH value type does not match the array",
                    span,
                ));
            }
        }
        if request.across_characters && start < end {
            let mut indices = Vec::with_capacity(prefix.len() + 1);
            indices.push(start);
            indices.extend_from_slice(&prefix);
            self.normalize_variable_indices(request.variable, &indices, span)?;
        }
        let mut count = 0_i64;
        let mut indices = Vec::with_capacity(prefix.len() + 1);
        if request.across_characters {
            indices.push(start);
            indices.extend_from_slice(&prefix);
        } else {
            indices.extend_from_slice(&prefix);
            indices.push(start);
        }
        let axis = if request.across_characters {
            0
        } else {
            prefix.len()
        };
        for index in start..end {
            indices[axis] = index;
            if request.character
                && (indices[0] < 0 || indices[0] >= i64::from(self.data.character_count))
            {
                self.normalize_variable_indices(request.variable, &indices, span)?;
            }
            let candidate = self.get(request.variable, &indices);
            let matches = match request.predicate {
                brera_core::ArrayPredicate::Match => match request.value_type {
                    ValueType::Integer => {
                        candidate.as_int() == match_value.as_ref().expect("MATCH value").as_int()
                    }
                    ValueType::String => {
                        let expected = match_value.as_ref().expect("MATCH value");
                        match (candidate, expected) {
                            (Value::Text(left), Value::Text(right)) => left == right,
                            (Value::Text(text), Value::Empty)
                            | (Value::Empty, Value::Text(text)) => text.is_empty(),
                            (Value::Empty, Value::Empty) => true,
                            _ => candidate.as_era_string() == expected.as_era_string(),
                        }
                    }
                },
                brera_core::ArrayPredicate::InRange => {
                    let candidate = candidate.as_int();
                    request.minimum.expect("INRANGE minimum") <= candidate
                        && candidate < request.maximum.expect("INRANGE maximum")
                }
            };
            count += i64::from(matches);
        }
        Ok(count)
    }

    pub(super) fn start_character_find(
        &mut self,
        machine: &mut ExpressionMachine,
        input: CharacterFindInput,
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_reference_checked(input.target.variable, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        let rank_valid = if layout.dimensions.is_empty() {
            input.target.indices.len() <= 1
        } else if layout.dimensions.len() == 1 {
            input.target.indices.len() <= 2
        } else {
            input.target.indices.len() == layout.dimensions.len() + 1
        };
        if !layout.character || !rank_valid {
            return Err(self.fault(
                "E_CHARACTER_FIND_TYPE",
                "character search requires every non-character index",
                span,
            ));
        }
        let request = CharacterFindRequest {
            target: input.target,
            variable,
            value_type: layout.value_type,
            dimensions: layout.dimensions.clone(),
            value: input.value,
            start: input.start,
            end: input.end,
            last: input.last,
        };
        let skip_slot = request.target.indices.len() == request.dimensions.len() + 1;
        let first = usize::from(skip_slot);
        if let Some(index) = request.target.indices.get(first).cloned() {
            machine.push(
                index,
                ExpressionSink::CharacterFindIndex {
                    request,
                    next: first + 1,
                    values: if skip_slot { vec![0] } else { Vec::new() },
                },
            );
        } else {
            let fixed = self.array_scan_prefix_values(
                if skip_slot { vec![0] } else { Vec::new() },
                &request.dimensions,
                true,
                true,
                "character search",
                span,
            )?;
            self.continue_character_find_start(machine, request, fixed, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_character_find_start(
        &mut self,
        machine: &mut ExpressionMachine,
        mut request: CharacterFindRequest,
        fixed: Vec<i64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(start) = request.start.clone() {
            if request.end.is_none() {
                request.end = Some(vec![ExprOp::Int(i64::from(self.data.character_count))].into());
            }
            machine.push(start, ExpressionSink::CharacterFindStart { request, fixed });
        } else {
            self.continue_character_find_end(machine, request, fixed, 0, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_character_find_end(
        &mut self,
        machine: &mut ExpressionMachine,
        request: CharacterFindRequest,
        fixed: Vec<i64>,
        start: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(end) = request.end.clone() {
            machine.push(
                end,
                ExpressionSink::CharacterFindEnd {
                    request,
                    fixed,
                    start,
                },
            );
        } else {
            self.continue_character_find_value(
                machine,
                request,
                fixed,
                start,
                i64::from(self.data.character_count),
                span,
            )?;
        }
        Ok(())
    }

    pub(super) fn continue_character_find_value(
        &mut self,
        machine: &mut ExpressionMachine,
        request: CharacterFindRequest,
        fixed: Vec<i64>,
        start: i64,
        end: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if start < 0
            || start >= i64::from(self.data.character_count)
            || end < 0
            || end > i64::from(self.data.character_count)
        {
            return Err(self.fault(
                "E_CHARACTER_FIND_RANGE",
                "character search range is outside CHARANUM",
                span,
            ));
        }
        machine.push(
            request.value.clone(),
            ExpressionSink::CharacterFindValue {
                request,
                fixed,
                start,
                end,
            },
        );
        Ok(())
    }

    pub(super) fn finish_character_find(
        &self,
        request: &CharacterFindRequest,
        fixed: &[i64],
        start: i64,
        end: i64,
        comparison: Value,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let compatible = matches!(
            (request.value_type, &comparison),
            (ValueType::Integer, Value::Int(_))
                | (ValueType::String, Value::Text(_) | Value::Empty)
        );
        if !compatible {
            return Err(self.fault(
                "E_CHARACTER_FIND_TYPE",
                "character search value type does not match the variable",
                span,
            ));
        }
        if start >= end {
            return Ok(-1);
        }
        let mut slot = if request.last { end - 1 } else { start };
        let mut indices = Vec::with_capacity(fixed.len() + 1);
        indices.push(slot);
        indices.extend_from_slice(fixed);
        self.normalize_variable_indices(request.variable, &indices, span)?;
        let limit = if request.last { start - 1 } else { end };
        let step = if request.last { -1 } else { 1 };
        while slot != limit {
            indices[0] = slot;
            if slot >= i64::from(self.data.character_count) {
                self.normalize_variable_indices(request.variable, &indices, span)?;
            }
            let candidate = self.get(request.variable, &indices);
            let matches = match request.value_type {
                ValueType::Integer => candidate.as_int() == comparison.as_int(),
                ValueType::String => candidate.as_era_string() == comparison.as_era_string(),
            };
            if matches {
                return Ok(slot);
            }
            slot += step;
        }
        Ok(-1)
    }

    pub(super) fn array_find_request(
        &self,
        input: ArrayFindExpr,
        span: Span,
    ) -> Result<ArrayFindRequest, VmEvent> {
        let variable = self.resolve_reference_checked(input.target.variable, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        let rank_valid = layout.dimensions.len() == 1
            && if layout.character {
                input.target.indices.len() <= 2
            } else {
                input.target.indices.len() <= 1
            };
        if !rank_valid {
            return Err(self.fault(
                "E_ARRAY_FIND_TYPE",
                "array search requires a one-dimensional integer or string array",
                span,
            ));
        }
        Ok(ArrayFindRequest {
            target: input.target,
            variable,
            value_type: layout.value_type,
            dimensions: layout.dimensions.clone(),
            character: layout.character,
            length: i64::from(layout.dimensions[0]),
            value: input.value,
            start: input.start,
            end: input.end,
            complete: input.complete,
            last: input.last,
        })
    }

    pub(super) fn start_array_find(
        &mut self,
        machine: &mut ExpressionMachine,
        input: ArrayFindExpr,
        span: Span,
    ) -> Result<(), VmEvent> {
        let request = self.array_find_request(input, span)?;
        if let Some(result) = self.simple_escaped_array_find(&request, span) {
            machine
                .push_value(Value::Int(result?))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
            return Ok(());
        }
        if let Some(start) = request.start.clone() {
            machine.push(start, ExpressionSink::ArrayFindStart { request });
        } else {
            self.continue_array_find_end(machine, request, 0, span)?;
        }
        Ok(())
    }

    pub(super) fn simple_escaped_array_find(
        &mut self,
        request: &ArrayFindRequest,
        span: Span,
    ) -> Option<Result<i64, VmEvent>> {
        if request.character
            || request.value_type != ValueType::String
            || !request.target.indices.is_empty()
        {
            return None;
        }
        let bound = |value: &Option<ExprCode>, default| match value {
            None => Some(default),
            Some(value) => match value.as_slice() {
                [ExprOp::Int(value)] => Some(*value),
                _ => None,
            },
        };
        let start = bound(&request.start, 0)?;
        let end = bound(&request.end, request.length)?;
        if start < 0 || start > request.length || end < 0 || end > request.length {
            return None;
        }
        if bound(&request.complete, 0)? == 0 {
            return None;
        }
        let [ExprOp::Builtin(escape)] = request.value.as_slice() else {
            return None;
        };
        if escape.builtin != builtin_id::ESCAPE {
            return None;
        }
        let [value] = escape.arguments.as_slice() else {
            return None;
        };
        let value = self.single_value(value)?;
        let comparison = match &value {
            Value::Text(EraString::Utf8(text))
                if text.chars().all(|ch| ch.is_alphanumeric() || ch == '_') =>
            {
                self.record_builtin(builtin_id::ESCAPE);
                Ok(value)
            }
            _ => self.eval_builtin(builtin_id::ESCAPE, &[value], span),
        };
        Some(comparison.and_then(|comparison| {
            self.finish_array_find(request, (start, end, true), Vec::new(), comparison, span)
        }))
    }

    pub(super) fn continue_array_find_end(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayFindRequest,
        start: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(end) = request.end.clone() {
            machine.push(end, ExpressionSink::ArrayFindEnd { request, start });
        } else {
            let end = request.length;
            self.continue_array_find_complete(machine, request, start, end, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_find_complete(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayFindRequest,
        start: i64,
        end: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(complete) = request.complete.clone() {
            machine.push(
                complete,
                ExpressionSink::ArrayFindComplete {
                    request,
                    start,
                    end,
                },
            );
        } else {
            self.continue_array_find_indices(machine, request, start, end, false, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_find_indices(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayFindRequest,
        start: i64,
        end: i64,
        complete: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(index) = request.target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::ArrayFindIndex {
                    request,
                    start,
                    end,
                    complete,
                    next: 1,
                    values: Vec::new(),
                },
            );
        } else {
            self.continue_array_find_value(
                machine,
                request,
                (start, end, complete),
                Vec::new(),
                span,
            )?;
        }
        Ok(())
    }

    pub(super) fn continue_array_find_value(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayFindRequest,
        bounds: ArrayFindBounds,
        raw: Vec<i64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (start, end, complete) = bounds;
        let prefix = self.array_scan_prefix_values(
            raw,
            &request.dimensions,
            request.character,
            false,
            "array search",
            span,
        )?;
        if start < 0 || start > request.length || end < 0 || end > request.length {
            return Err(self.fault(
                "E_ARRAY_FIND_RANGE",
                "array search range is out of bounds",
                span,
            ));
        }
        machine.push(
            request.value.clone(),
            ExpressionSink::ArrayFindValue {
                request,
                start,
                end,
                complete,
                prefix,
            },
        );
        Ok(())
    }

    pub(super) fn finish_array_find(
        &mut self,
        request: &ArrayFindRequest,
        bounds: ArrayFindBounds,
        prefix: Vec<i64>,
        comparison: Value,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let (start, end, complete) = bounds;
        let comparison = match (request.value_type, comparison) {
            (ValueType::Integer, Value::Int(value)) => ArrayFindComparison::Integer(value),
            (ValueType::String, Value::Text(value)) => ArrayFindComparison::String(value),
            (ValueType::String, Value::Empty) => ArrayFindComparison::String(EraString::new()),
            _ => {
                return Err(self.fault(
                    "E_ARRAY_FIND_TYPE",
                    "array search value type does not match the variable",
                    span,
                ));
            }
        };
        let cache_key = ArrayFindCacheKey {
            prefix: prefix.clone(),
            start,
            end,
            last: request.last,
            complete,
            comparison,
        };
        if let Some(result) = self
            .array_find_cache
            .get(&request.variable)
            .and_then(|cache| cache.entries.get(&cache_key))
            .copied()
        {
            #[cfg(feature = "vm-profile")]
            self.profile
                .search(request.variable, self.current_function, true);
            return Ok(result);
        }
        #[cfg(feature = "vm-profile")]
        self.profile
            .search(request.variable, self.current_function, false);
        let mut literal = None;
        let utf16_literal = OnceCell::new();
        let pattern = match &cache_key.comparison {
            ArrayFindComparison::String(source) => {
                if !has_surrogate(source)
                    && let Some(value) = literal_regex(match source {
                        EraString::Utf8(value) => Cow::Borrowed(value.as_str()),
                        EraString::Utf16(_) => Cow::Owned(source.to_string_lossy()),
                    })
                {
                    literal = Some(value);
                    None
                } else {
                    Some(self.cached_regex_era(
                        "array search",
                        source,
                        "E_ARRAY_FIND_REGEX",
                        span,
                    )?)
                }
            }
            ArrayFindComparison::Integer(_) => None,
        };
        if request.character && start < end {
            let mut indices = prefix.clone();
            indices.push(start);
            self.normalize_variable_indices(request.variable, &indices, span)?;
        }
        let matches = |candidate: &Value| -> Result<bool, VmEvent> {
            match (&cache_key.comparison, &literal, &pattern) {
                (ArrayFindComparison::Integer(expected), _, _) => {
                    Ok(candidate.as_int() == *expected)
                }
                (_, Some(expected), _) => Ok(string_value_matches(
                    candidate,
                    expected,
                    complete,
                    &utf16_literal,
                )),
                (_, None, Some(pattern)) => {
                    let converted;
                    let candidate = match candidate {
                        Value::Text(value) => value,
                        value => {
                            converted = value.as_era_string();
                            &converted
                        }
                    };
                    let candidate = brera_core::encode_regex_text(candidate);
                    pattern
                        .find(&candidate)
                        .map(|found| {
                            found.is_some_and(|found| {
                                !complete || (found.start() == 0 && found.end() == candidate.len())
                            })
                        })
                        .map_err(|error| self.regex_runtime_fault("array search", error, span))
                }
                _ => Ok(false),
            }
        };
        let mut indices = prefix;
        indices.push(start);
        #[cfg(feature = "vm-profile")]
        let mut scanned = 0;
        if request.last {
            for index in (start..end).rev() {
                *indices.last_mut().expect("array search index") = index;
                #[cfg(feature = "vm-profile")]
                {
                    scanned += 1;
                }
                if matches(self.get(request.variable, &indices))? {
                    #[cfg(feature = "vm-profile")]
                    self.profile
                        .search_cells(request.variable, self.current_function, scanned);
                    self.cache_array_find_result(request.variable, cache_key, index);
                    return Ok(index);
                }
            }
        } else {
            for index in start..end {
                *indices.last_mut().expect("array search index") = index;
                #[cfg(feature = "vm-profile")]
                {
                    scanned += 1;
                }
                if matches(self.get(request.variable, &indices))? {
                    #[cfg(feature = "vm-profile")]
                    self.profile
                        .search_cells(request.variable, self.current_function, scanned);
                    self.cache_array_find_result(request.variable, cache_key, index);
                    return Ok(index);
                }
            }
        }
        #[cfg(feature = "vm-profile")]
        self.profile
            .search_cells(request.variable, self.current_function, scanned);
        self.cache_array_find_result(request.variable, cache_key, -1);
        Ok(-1)
    }

    pub(super) fn array_scan_prefix_values(
        &self,
        raw: Vec<i64>,
        dimensions: &[u32],
        character: bool,
        across_characters: bool,
        operation: &str,
        span: Span,
    ) -> Result<Vec<i64>, VmEvent> {
        if across_characters {
            let default_inner = [0];
            let inner = if dimensions.len() == 1 && raw.is_empty() {
                default_inner.as_slice()
            } else if raw.len() == dimensions.len() + 1 {
                &raw[1..]
            } else if raw.len() == dimensions.len() {
                raw.as_slice()
            } else {
                return Err(self.fault(
                    "E_ARRAY_TARGET",
                    &format!("{operation} has an invalid character-array reference"),
                    span,
                ));
            };
            return Ok(inner.to_vec());
        }

        let fixed_dimensions = &dimensions[..dimensions.len() - 1];
        let final_index_supplied = if character {
            raw.len() == dimensions.len() + 1 || (dimensions.len() == 1 && raw.len() == 1)
        } else {
            raw.len() == dimensions.len()
        };
        if final_index_supplied
            && let Some(&index) = raw.last()
            && (index < 0 || index >= i64::from(dimensions[dimensions.len() - 1]))
        {
            return Err(self.fault(
                "E_INDEX_RANGE",
                &format!("{operation} fixed index is out of range"),
                span,
            ));
        }
        let (slot, inner) = if character {
            if dimensions.len() == 1 && raw.is_empty() {
                let slot = self
                    .resolve_variable("TARGET")
                    .map(|target| self.get(target, &[]).as_int())
                    .unwrap_or(0);
                (Some(slot), raw.as_slice())
            } else if raw.len() == dimensions.len() + 1 {
                (Some(raw[0]), &raw[1..raw.len() - 1])
            } else if dimensions.len() == 1 && raw.len() == 1 {
                let slot = self
                    .resolve_variable("TARGET")
                    .map(|target| self.get(target, &[]).as_int())
                    .unwrap_or(0);
                (Some(slot), &raw[..raw.len().saturating_sub(1)])
            } else {
                return Err(self.fault(
                    "E_ARRAY_TARGET",
                    &format!("{operation} has an invalid character-array reference"),
                    span,
                ));
            }
        } else if raw.len() == dimensions.len() {
            (None, &raw[..raw.len() - 1])
        } else if raw.len() + 1 == dimensions.len() {
            (None, raw.as_slice())
        } else {
            return Err(self.fault(
                "E_ARRAY_TARGET",
                &format!("{operation} has an invalid array reference"),
                span,
            ));
        };
        if let Some(slot) = slot
            && (slot < 0 || slot >= i64::from(self.data.character_count))
        {
            return Err(self.fault(
                "E_CHARACTER_RANGE",
                &format!("{operation} character index is out of range"),
                span,
            ));
        }
        if inner
            .iter()
            .zip(fixed_dimensions)
            .any(|(&index, &size)| index < 0 || index >= i64::from(size))
        {
            return Err(self.fault(
                "E_INDEX_RANGE",
                &format!("{operation} fixed index is out of range"),
                span,
            ));
        }
        let mut prefix = Vec::with_capacity(inner.len() + usize::from(character));
        if let Some(slot) = slot {
            prefix.push(slot);
        }
        prefix.extend_from_slice(inner);
        Ok(prefix)
    }

    pub(super) fn validate_array_fill(
        &self,
        id: VariableId,
        value: &Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(layout) = self.resolved_layout(id) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        let compatible = matches!(
            (layout.value_type, value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        );
        if !compatible {
            return Err(self.fault(
                "E_ASSIGN_TYPE",
                "array fill value does not match variable type",
                span,
            ));
        }
        Ok(())
    }

    pub(super) fn read_array_range(
        &self,
        target: &ArraySliceTarget,
        start: usize,
        end: usize,
    ) -> Vec<Value> {
        if let Some(values) = self.read_reference_range(target.variable, &target.prefix, start, end)
        {
            return values;
        }
        if target.prefix.is_empty()
            && !self.is_reference_storage_bound(target.variable)
            && let Some(Some(values)) = self.data.dense_variables.get(target.variable as usize)
        {
            return values[start..end].to_vec();
        }
        let mut indices = target.prefix.clone();
        indices.push(0);
        (start..end)
            .map(|index| {
                *indices.last_mut().expect("array index") = index as i64;
                self.get(target.variable, &indices).clone()
            })
            .collect()
    }

    pub(super) fn write_array_range(
        &mut self,
        target: &ArraySliceTarget,
        start: usize,
        values: Vec<Value>,
    ) {
        if self.write_reference_range(target.variable, &target.prefix, start, &values) {
            return;
        }
        let mut indices = target.prefix.clone();
        indices.push(0);
        for (offset, value) in values.into_iter().enumerate() {
            *indices.last_mut().expect("array index") = (start + offset) as i64;
            self.set_internal(target.variable, indices.clone(), value);
        }
    }

    pub(super) fn array_multi_sort(
        &mut self,
        arrays: &[VariableId],
        span: Span,
    ) -> Result<i64, VmEvent> {
        let mut resolved = Vec::with_capacity(arrays.len());
        let mut seen = HashSet::with_capacity(arrays.len());
        for (index, variable) in arrays.iter().copied().enumerate() {
            let variable = self.resolve_reference_checked(variable, span)?;
            let layout_variable = self.reference_storage_layout(variable);
            let Some(layout) = self.program.variable_layouts.get(layout_variable as usize) else {
                return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
            };
            let rank_valid = if index == 0 {
                layout.dimensions.len() == 1
            } else {
                (1..=3).contains(&layout.dimensions.len())
            };
            if layout.character
                || layout.constant
                || layout.computed != ComputedVariable::None
                || !rank_valid
            {
                return Err(self.fault(
                    "E_ARRAYMSORT_VARIABLE",
                    "ARRAYMSORT requires mutable non-character arrays and a one-dimensional key",
                    span,
                ));
            }
            if !self.materialize_dense(variable) {
                return Err(self.fault(
                    "E_ARRAYMSORT_VARIABLE",
                    "ARRAYMSORT requires concrete dense arrays",
                    span,
                ));
            }
            if seen.insert(self.array_storage_identity(variable)) {
                resolved.push(variable);
            }
        }
        let Some(key) = resolved.first().copied() else {
            return Err(self.fault(
                "E_ARRAYMSORT_ARGS",
                "ARRAYMSORT requires at least one array",
                span,
            ));
        };
        let key_layout = self.reference_storage_layout(key);
        if self.program.variable_layouts[key_layout as usize].value_type == ValueType::String {
            self.record_approximation("ARRAYMSORT", "icu-root-collation", span);
        }
        let key_values = self.read_dense_values(key).ok_or_else(|| {
            self.fault(
                "E_ARRAYMSORT_VARIABLE",
                "array storage is unavailable",
                span,
            )
        })?;
        let key_length = key_values
            .iter()
            .position(array_sort_terminator)
            .unwrap_or(key_values.len());
        let mut order = (0..key_length).collect::<Vec<_>>();
        order.sort_by(|left, right| compare_values(&key_values[*left], &key_values[*right]));

        for variable in &resolved {
            let layout_variable = self.reference_storage_layout(*variable);
            let dimensions = &self.program.variable_layouts[layout_variable as usize].dimensions;
            if dimensions
                .first()
                .is_none_or(|length| (*length as usize) < order.len())
            {
                return Ok(0);
            }
        }
        for variable in resolved {
            let layout_variable = self.reference_storage_layout(variable);
            let dimensions = self.program.variable_layouts[layout_variable as usize]
                .dimensions
                .clone();
            let mut values = self.read_dense_values(variable).ok_or_else(|| {
                self.fault(
                    "E_ARRAYMSORT_VARIABLE",
                    "array storage is unavailable",
                    span,
                )
            })?;
            if !reorder_array_rows(&mut values, &dimensions, &order) {
                return Err(self.fault(
                    "E_ARRAYMSORT_LAYOUT",
                    "ARRAYMSORT array storage does not match its declared dimensions",
                    span,
                ));
            }
            if !self.write_dense_values(variable, &values) {
                return Err(self.fault(
                    "E_ARRAYMSORT_LAYOUT",
                    "ARRAYMSORT array storage does not match its declared dimensions",
                    span,
                ));
            }
        }
        Ok(1)
    }

    pub(super) fn continue_array_multi_sort_ex_fixed(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayMultiSortExRequest,
        ascending: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(fixed_length) = request.fixed_length.clone() {
            machine.push(
                fixed_length,
                ExpressionSink::ArrayMultiSortExFixed { request, ascending },
            );
        } else {
            self.continue_array_multi_sort_ex_key(machine, request, ascending, -1, span)?;
        }
        Ok(())
    }

    pub(super) fn continue_array_multi_sort_ex_key(
        &mut self,
        machine: &mut ExpressionMachine,
        request: ArrayMultiSortExRequest,
        ascending: bool,
        fixed_length: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        if let Some(key_variable) = request.key_variable {
            let key_variable = self.resolve_reference_checked(key_variable, span)?;
            let value = self.finish_array_multi_sort_ex(
                Some(key_variable),
                None,
                request.arrays,
                ascending,
                fixed_length,
                span,
            )?;
            machine
                .push_value(Value::Int(value))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))
        } else {
            machine.push(
                request.key,
                ExpressionSink::ArrayMultiSortExKey {
                    arrays: request.arrays,
                    ascending,
                    fixed_length,
                },
            );
            Ok(())
        }
    }

    pub(super) fn finish_array_multi_sort_ex(
        &mut self,
        key_variable: Option<VariableId>,
        key_name: Option<String>,
        arrays: VariableId,
        ascending: bool,
        fixed_length: i64,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let key_variable = match key_variable {
            Some(variable) => variable,
            None => {
                let name = key_name.ok_or_else(|| {
                    self.fault(
                        "E_EXPR_STATE",
                        "ARRAYMSORTEX dynamic key name is missing",
                        span,
                    )
                })?;
                let base = name
                    .split_once(':')
                    .map_or(name.as_str(), |(base, _)| base)
                    .trim();
                if self.resolve_variable(base).is_none() {
                    return Err(self.fault(
                        "E_ARRAYMSORTEX_KEY",
                        "ARRAYMSORTEX key variable does not exist",
                        span,
                    ));
                }
                let variable = self.dynamic_variable_target(&name, span)?.variable;
                self.resolve_reference_checked(variable, span)?
            }
        };
        self.validate_multi_sort_array(key_variable, true, "ARRAYMSORTEX key", span)?;
        let key_layout = self.reference_storage_layout(key_variable);
        if self.program.variable_layouts[key_layout as usize].value_type == ValueType::String {
            self.record_approximation("ARRAYMSORTEX", "icu-root-collation", span);
        }

        let arrays = self.resolve_reference_checked(arrays, span)?;
        let array_names_layout_variable = self.reference_storage_layout(arrays);
        let Some(array_names_layout) = self
            .program
            .variable_layouts
            .get(array_names_layout_variable as usize)
        else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if array_names_layout.value_type != ValueType::String
            || array_names_layout.dimensions.len() != 1
            || array_names_layout.character
            || array_names_layout.constant
        {
            return Err(self.fault(
                "E_ARRAYMSORTEX_NAMES",
                "ARRAYMSORTEX array-name list must be a mutable non-character string array",
                span,
            ));
        }
        if !self.materialize_dense(arrays) {
            return Err(self.fault(
                "E_ARRAYMSORTEX_NAMES",
                "ARRAYMSORTEX array-name list must be a concrete dense array",
                span,
            ));
        }
        let Some(array_names) = self.read_dense_values(arrays) else {
            return Err(self.fault(
                "E_ARRAYMSORTEX_NAMES",
                "ARRAYMSORTEX array-name list must be a concrete dense array",
                span,
            ));
        };
        let mut targets = Vec::with_capacity(array_names.len());
        let mut seen = HashSet::with_capacity(array_names.len());
        for name in array_names {
            let Some(name) = dynamic_name_string(&name) else {
                return Err(self.fault(
                    "E_ARRAYMSORTEX_VARIABLE",
                    "ARRAYMSORTEX target variable does not exist",
                    span,
                ));
            };
            let base = name
                .split_once(':')
                .map_or(name.as_str(), |(base, _)| base)
                .trim();
            if self.resolve_variable(base).is_none() {
                return Err(self.fault(
                    "E_ARRAYMSORTEX_VARIABLE",
                    &format!("ARRAYMSORTEX target variable {name:?} does not exist"),
                    span,
                ));
            }
            let variable = self.dynamic_variable_target(&name, span)?.variable;
            let variable = self.resolve_reference_checked(variable, span)?;
            self.validate_multi_sort_array(variable, false, "ARRAYMSORTEX target", span)?;
            if seen.insert(self.array_storage_identity(variable)) {
                targets.push(variable);
            }
        }

        let key_values = self.read_dense_values(key_variable).ok_or_else(|| {
            self.fault("E_ARRAYMSORTEX_KEY", "array storage is unavailable", span)
        })?;
        let length = if fixed_length > 0 {
            usize::try_from(fixed_length)
                .unwrap_or(usize::MAX)
                .min(key_values.len())
        } else if fixed_length == -1 {
            match self.program.variable_layouts[key_layout as usize].value_type {
                ValueType::Integer => key_values
                    .iter()
                    .position(array_sort_terminator)
                    .unwrap_or(key_values.len()),
                ValueType::String => {
                    if key_values.iter().any(array_sort_terminator) {
                        return Ok(0);
                    }
                    key_values.len()
                }
            }
        } else {
            key_values.len()
        };
        let mut order = (0..length).collect::<Vec<_>>();
        order.sort_by(|left, right| {
            let order = compare_values(&key_values[*left], &key_values[*right]);
            if ascending { order } else { order.reverse() }
        });

        for variable in &targets {
            let layout_variable = self.reference_storage_layout(*variable);
            let dimensions = &self.program.variable_layouts[layout_variable as usize].dimensions;
            if dimensions
                .first()
                .is_none_or(|value| (*value as usize) < order.len())
            {
                return Ok(0);
            }
        }
        for variable in targets {
            let layout_variable = self.reference_storage_layout(variable);
            let dimensions = self.program.variable_layouts[layout_variable as usize]
                .dimensions
                .clone();
            let mut values = self.read_dense_values(variable).ok_or_else(|| {
                self.fault(
                    "E_ARRAYMSORTEX_VARIABLE",
                    "array storage is unavailable",
                    span,
                )
            })?;
            if !reorder_array_rows(&mut values, &dimensions, &order) {
                return Err(self.fault(
                    "E_ARRAYMSORTEX_LAYOUT",
                    "ARRAYMSORTEX array storage does not match its declared dimensions",
                    span,
                ));
            }
            if !self.write_dense_values(variable, &values) {
                return Err(self.fault(
                    "E_ARRAYMSORTEX_LAYOUT",
                    "ARRAYMSORTEX array storage does not match its declared dimensions",
                    span,
                ));
            }
        }
        Ok(1)
    }

    pub(super) fn validate_multi_sort_array(
        &mut self,
        variable: VariableId,
        key: bool,
        label: &str,
        span: Span,
    ) -> Result<(), VmEvent> {
        let layout_variable = self.reference_storage_layout(variable);
        let Some(layout) = self.program.variable_layouts.get(layout_variable as usize) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        let rank_valid = if key {
            layout.dimensions.len() == 1
        } else {
            (1..=3).contains(&layout.dimensions.len())
        };
        if layout.character
            || layout.constant
            || layout.computed != ComputedVariable::None
            || !rank_valid
        {
            return Err(self.fault(
                "E_ARRAYMSORTEX_VARIABLE",
                &format!("{label} must be a mutable concrete non-character array"),
                span,
            ));
        }
        if !self.materialize_dense(variable) {
            return Err(self.fault(
                "E_ARRAYMSORTEX_VARIABLE",
                &format!("{label} must be a mutable concrete non-character array"),
                span,
            ));
        }
        Ok(())
    }
}

fn regex_meta(value: char) -> bool {
    matches!(
        value,
        '$' | '(' | ')' | '*' | '+' | '.' | '?' | '[' | '\\' | '^' | '{' | '|'
    )
}

fn literal_regex(pattern: Cow<'_, str>) -> Option<Cow<'_, str>> {
    if !pattern.chars().any(regex_meta) {
        return Some(pattern);
    }
    let mut output = String::with_capacity(pattern.len());
    let mut chars = pattern.chars();
    while let Some(value) = chars.next() {
        if value == '\\' {
            let escaped = chars.next()?;
            output.push(match escaped {
                't' => '\t',
                'n' => '\n',
                'f' => '\u{000c}',
                'r' => '\r',
                ' ' | '#' | '$' | '(' | ')' | '*' | '+' | '.' | '?' | '[' | '\\' | '^' | '{'
                | '|' => escaped,
                _ => return None,
            });
        } else if regex_meta(value) {
            return None;
        } else {
            output.push(value);
        }
    }
    Some(Cow::Owned(output))
}

fn string_value_matches(
    candidate: &Value,
    expected: &str,
    complete: bool,
    utf16_expected: &OnceCell<Vec<u16>>,
) -> bool {
    match candidate {
        Value::Text(brera_core::EraString::Utf8(candidate)) => {
            if complete {
                candidate == expected
            } else {
                candidate.contains(expected)
            }
        }
        Value::Text(brera_core::EraString::Utf16(candidate)) => {
            let expected = utf16_expected.get_or_init(|| expected.encode_utf16().collect());
            if complete {
                candidate == expected
            } else if expected.is_empty() {
                true
            } else {
                candidate
                    .windows(expected.len())
                    .any(|window| window == expected.as_slice())
            }
        }
        Value::Empty => expected.is_empty(),
        Value::Int(candidate) => {
            let candidate = candidate.to_string();
            if complete {
                candidate == expected
            } else {
                candidate.contains(expected)
            }
        }
    }
}

fn has_surrogate(value: &brera_core::EraString) -> bool {
    match value {
        EraString::Utf8(value) => value.chars().any(|value| (value as u32) > 0xffff),
        EraString::Utf16(value) => value.iter().any(|unit| (0xd800..=0xdfff).contains(unit)),
    }
}

#[cfg(test)]
mod tests {
    use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};

    use super::*;

    #[test]
    fn exact_search_cache_probes_changed_values_and_bounds_mixed_scans() {
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "arrays.erb".into(),
                    text: "#DIMS NAMES, 8\n@SYSTEM_TITLE\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        );
        let variable = vm.variable_ids["NAMES"];
        vm.set_internal(variable, vec![0], Value::string("a"));
        vm.set_internal(variable, vec![1], Value::string("b"));
        let scope = ExactSearchScope {
            start: 0,
            end: 8,
            last: false,
        };
        vm.cache_array_find_result(variable, scope.key("a"), 0);
        vm.cache_array_find_result(variable, scope.key("b"), 1);
        vm.cache_array_find_result(variable, scope.key("x"), -1);
        vm.cache_array_find_result(variable, scope.key("한글"), -1);
        assert_eq!(vm.array_find_cache[&variable].exact_scope, Some(scope));
        vm.set_internal(variable, vec![4], Value::string("other"));
        assert_eq!(vm.array_find_cache[&variable].entries.len(), 4);
        vm.set_internal(variable, vec![0], Value::string("b"));
        assert_eq!(vm.array_find_cache[&variable].entries[&scope.key("b")], 0);
        vm.set_internal(variable, vec![2], Value::string("x"));
        assert_eq!(vm.array_find_cache[&variable].entries[&scope.key("x")], 2);
        let cache = &vm.array_find_cache[&variable];
        assert_eq!(cache.bytes, vm.array_find_cache_bytes);
        assert_eq!(cache.entries.len(), vm.array_find_cache_entries);

        let reverse = ExactSearchScope {
            last: true,
            ..scope
        };
        vm.clear_array_find_cache();
        vm.set_internal(variable, vec![0], Value::string("a"));
        vm.set_internal(variable, vec![3], Value::string("a"));
        vm.cache_array_find_result(variable, reverse.key("a"), 3);
        vm.set_internal(variable, vec![0], Value::string("b"));
        assert_eq!(vm.array_find_cache[&variable].entries.len(), 1);
        vm.set_internal(variable, vec![3], Value::string("b"));
        assert!(vm.array_find_cache.is_empty());
        assert_eq!(vm.array_find_cache_bytes, 0);

        vm.set_internal(
            variable,
            vec![0],
            Value::Text(EraString::Utf16(vec![b'x' as u16])),
        );
        vm.cache_array_find_result(variable, scope.key("x"), 0);
        vm.set_internal(variable, vec![0], Value::string("x"));
        assert_eq!(vm.array_find_cache[&variable].entries.len(), 1);
        vm.set_internal(
            variable,
            vec![0],
            Value::Text(EraString::Utf16(vec![0xd800])),
        );
        assert!(vm.array_find_cache.is_empty());
        vm.cache_array_find_result(variable, scope.key("x"), -1);
        vm.set_internal(
            variable,
            vec![0],
            Value::Text(EraString::Utf16(vec![0xd801])),
        );
        assert_eq!(vm.array_find_cache[&variable].entries.len(), 1);
        vm.set_internal(variable, vec![0], Value::string("x"));
        assert_eq!(vm.array_find_cache[&variable].entries[&scope.key("x")], 0);

        for i in 0..65 {
            vm.cache_array_find_result(variable, scope.key(&format!("key{i}")), -1);
        }
        vm.cache_array_find_result(variable, scope.key("^regex$"), -1);
        assert_eq!(vm.array_find_cache[&variable].exact_scope, None);
        vm.set_internal(variable, vec![0], Value::string("changed"));
        assert!(vm.array_find_cache.is_empty());
        assert_eq!(vm.array_find_cache_entries, 0);
        assert_eq!(vm.array_find_cache_bytes, 0);
    }

    #[test]
    fn literal_search_preserves_utf16_and_escaped_patterns() {
        let plain = literal_regex(Cow::Borrowed("plain")).unwrap();
        assert!(matches!(plain, Cow::Borrowed("plain")));
        let escaped = literal_regex(Cow::Borrowed(r"a\.b")).unwrap();
        assert_eq!(escaped, "a.b");
        assert!(literal_regex(Cow::Borrowed("a.b")).is_none());
        assert!(has_surrogate(&EraString::from("🙂")));
        assert!(!has_surrogate(&EraString::from("문자")));
        let value = Value::Text(EraString::Utf16(vec![
            0xd800,
            u16::from(b'a'),
            u16::from(b'.'),
            u16::from(b'b'),
        ]));
        let expected = OnceCell::new();
        assert!(string_value_matches(&value, &escaped, false, &expected));
        assert!(!string_value_matches(&value, &escaped, true, &expected));
    }

    fn run(source: &str) -> String {
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "arrays.erb".into(),
                    text: source.into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        );
        let mut output = String::new();
        for _ in 0..16 {
            match vm.run(100) {
                VmEvent::OutputBatch { ops } => {
                    for op in ops {
                        match op {
                            OutputOp::Text { text } => output.push_str(&text.to_string_lossy()),
                            OutputOp::Newline => output.push('\n'),
                            _ => {}
                        }
                    }
                }
                VmEvent::Halt { .. } => return output,
                event => panic!("unexpected event: {event:?}"),
            }
        }
        panic!("fixture did not halt");
    }

    #[test]
    fn forwarded_sparse_reference_array_ranges() {
        assert_eq!(
            run(
                "@SYSTEM_TITLE\nCALL OWNER\nRETURN\n@OWNER\n#DIM DYNAMIC VALUES, 65536\nVARSET VALUES, 5\nVALUES:1 = 3\nVALUES:2 = 1\nVALUES:3 = 4\nVALUES:4 = 2\nCALL FORWARD, VALUES\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2},{VALUES:3},{VALUES:4},{VALUES:5},{VALUES:65535}\nRETURN\n@FORWARD(DATA)\n#DIM REF DATA\nCALL CHANGE, DATA\nRETURN\n@CHANGE(DATA)\n#DIM REF DATA\nARRAYSORT DATA, FORWARD, 1, 4\nARRAYSHIFT DATA, 1, 9, 2, 3\nARRAYREMOVE DATA, 3, 1\nRETURN\n"
            ),
            "5,1,9,3,5,5,0\n"
        );
    }

    #[test]
    fn array_multi_sort_deduplicates_resolved_aliases() {
        assert_eq!(
            run(
                "#DIM KEY, 3\n#DIM VALUES, 3\n@SYSTEM_TITLE\n#DIM REF ALIAS, 0\nKEY = 3, 1, 2\nVALUES = 30, 10, 20\nREFBYNAME ALIAS, \"KEY\"\nPRINTVL ARRAYMSORT(KEY, ALIAS, VALUES)\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2}\nRETURN\n",
            ),
            "1\n1,2,3\n10,20,30\n"
        );
    }

    #[test]
    fn array_multi_sort_ex_deduplicates_named_targets() {
        assert_eq!(
            run(
                "#DIM KEY, 3\n#DIM VALUES, 3\n#DIMS NAMES, 4\n@SYSTEM_TITLE\nKEY = 3, 1, 2\nVALUES = 30, 10, 20\nNAMES:0 = \"KEY\"\nNAMES:1 = \"KEY\"\nNAMES:2 = \"VALUES\"\nNAMES:3 = \"VALUES\"\nPRINTVL ARRAYMSORTEX(KEY, NAMES, 1, 3)\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}\nPRINTFORML {VALUES:0},{VALUES:1},{VALUES:2}\nRETURN\n",
            ),
            "1\n1,2,3\n10,20,30\n"
        );
    }

    #[test]
    fn array_multi_sort_accepts_indexed_whole_arrays() {
        assert_eq!(
            run(
                "#DIM KEY, 3\n#DIM VALUES, 3\n#DIM HITS\n@SYSTEM_TITLE\nKEY = 3, 1, 2\nVALUES = 30, 10, 20\nPRINTVL ARRAYMSORT(KEY:IDX(), VALUES:IDX())\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}:{VALUES:0},{VALUES:1},{VALUES:2}:{HITS}\nRETURN\n@IDX\n#FUNCTION\nHITS += 1\nRETURNF 1\n",
            ),
            "1\n1,2,3:10,20,30:0\n"
        );
    }

    #[test]
    fn array_multi_sort_ex_uses_direct_string_array_and_indexed_names() {
        assert_eq!(
            run(
                "#DIMS KEY, 3\n#DIM VALUES, 3\n#DIMS NAMES, 2\n#DIM HITS\n@SYSTEM_TITLE\nKEY:0 = \"c\"\nKEY:1 = \"a\"\nKEY:2 = \"b\"\nVALUES = 30, 10, 20\nNAMES:0 = \"KEY:1\"\nNAMES:1 = \"VALUES:1\"\nPRINTVL ARRAYMSORTEX(KEY:IDX(), NAMES:IDX(), 1, 3)\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}:{VALUES:0},{VALUES:1},{VALUES:2}:{HITS}\nRETURN\n@IDX\n#FUNCTION\nHITS += 1\nRETURNF 1\n",
            ),
            "1\na,b,c:10,20,30:0\n"
        );
        assert_eq!(
            run(
                "#DIM KEY, 3\n#DIM VALUES, 3\n#DIMS NAMES, 2\n@SYSTEM_TITLE\nKEY = 3, 1, 2\nVALUES = 30, 10, 20\nNAMES:0 = \"KEY\"\nNAMES:1 = \"VALUES:1\"\nPRINTVL ARRAYMSORTEX(\"KEY:1\", NAMES, 1, 3)\nPRINTFORML {KEY:0},{KEY:1},{KEY:2}:{VALUES:0},{VALUES:1},{VALUES:2}\nRETURN\n",
            ),
            "1\n1,2,3:10,20,30\n"
        );
    }

    #[test]
    fn indexed_replacement_array_does_not_evaluate_index() {
        assert_eq!(
            run(
                "#DIMS ITEMS, 2\n#DIM HITS\n@SYSTEM_TITLE\nITEMS:0 = \"A\"\nITEMS:1 = \"B\"\nPRINTSL REPLACE(\"xx\", \"x\", ITEMS:IDX(), 1)\nPRINTVL HITS\nRETURN\n@IDX\n#FUNCTION\nHITS += 1\nRETURNF 1\n",
            ),
            "AB\n0\n"
        );
    }

    #[test]
    fn array_scans_validate_the_final_target_index() {
        for (declaration, expression) in [
            ("#DIMS ITEMS, 2", "STRJOIN(ITEMS:IDX(), \",\")"),
            ("#DIM ITEMS, 2", "MAXARRAY(ITEMS:IDX())"),
            ("#DIM ITEMS, 2", "SUMARRAY(ITEMS:IDX())"),
            ("#DIM ITEMS, 2", "MATCH(ITEMS:IDX(), 1)"),
            ("#DIM ITEMS, 2", "FINDELEMENT(ITEMS:IDX(), 1)"),
            ("#DIM ITEMS, 2", "INRANGEARRAY(ITEMS:IDX(), 0, 2)"),
        ] {
            let statement = if expression.starts_with("STRJOIN") {
                "PRINTSL"
            } else {
                "PRINTVL"
            };
            let source = format!(
                "{declaration}\n@SYSTEM_TITLE\n{statement} {expression}\nRETURN\n@IDX\n#FUNCTION\nRETURNF 99\n"
            );
            let mut vm = Vm::new(
                compile_bundle(ProgramBundle {
                    profile: CompatibilityProfile::EmuEe,
                    sources: vec![ProgramSource {
                        path: "array.erb".into(),
                        text: source,
                        layer: 0,
                    }],
                    ..ProgramBundle::default()
                })
                .expect("compile fixture"),
            );
            assert!(
                matches!(vm.run(1_000), VmEvent::Fault { fault } if fault.code == "E_INDEX_RANGE"),
                "{expression}"
            );
        }
    }

    #[test]
    fn array_range_errors_follow_index_effects() {
        for expression in [
            "STRJOIN(ITEMS:IDX(), \",\", 0, -1)",
            "MAXARRAY(ITEMS:IDX(), -1, 1)",
        ] {
            let statement = if expression.starts_with("STRJOIN") {
                "PRINTSL"
            } else {
                "PRINTVL"
            };
            let source = format!(
                "#DIM ITEMS, 2\n#DIM HITS\n@SYSTEM_TITLE\n{statement} {expression}\nRETURN\n@IDX\n#FUNCTION\nHITS += 1\nRETURNF 0\n"
            );
            let mut vm = Vm::new(
                compile_bundle(ProgramBundle {
                    profile: CompatibilityProfile::EmuEe,
                    sources: vec![ProgramSource {
                        path: "array.erb".into(),
                        text: source,
                        layer: 0,
                    }],
                    ..ProgramBundle::default()
                })
                .expect("compile fixture"),
            );
            assert!(
                matches!(vm.run(1_000), VmEvent::Fault { .. }),
                "{expression}"
            );
            let hits = vm.resolve_variable("HITS").expect("HITS");
            assert_eq!(vm.get(hits, &[]).as_int(), 1, "{expression}");
        }
    }

    #[test]
    fn array_target_bounds_precede_range_validation() {
        for (declaration, expression, expected) in [
            (
                "#DIM ITEMS, 2",
                "MAXARRAY(ITEMS:IDX(), -1, 1)",
                "E_INDEX_RANGE",
            ),
            (
                "#DIM ITEMS, 2",
                "MATCH(ITEMS:IDX(), 1, -1, 1)",
                "E_INDEX_RANGE",
            ),
            (
                "#DIMS ITEMS, 2",
                "STRJOIN(ITEMS:IDX(), \",\", -1, 1)",
                "E_INDEX_RANGE",
            ),
            (
                "#DIMS ITEMS, 2",
                "STRJOIN(ITEMS:IDX(), \",\", 0, -1)",
                "E_STRJOIN_COUNT",
            ),
        ] {
            let statement = if expression.starts_with("STRJOIN") {
                "PRINTSL"
            } else {
                "PRINTVL"
            };
            let source = format!(
                "{declaration}\n@SYSTEM_TITLE\n{statement} {expression}\nRETURN\n@IDX\n#FUNCTION\nRETURNF 99\n"
            );
            let mut vm = Vm::new(
                compile_bundle(ProgramBundle {
                    profile: CompatibilityProfile::EmuEe,
                    sources: vec![ProgramSource {
                        path: "array.erb".into(),
                        text: source,
                        layer: 0,
                    }],
                    ..ProgramBundle::default()
                })
                .expect("compile fixture"),
            );
            assert!(
                matches!(vm.run(1_000), VmEvent::Fault { fault } if fault.code == expected),
                "{expression}"
            );
        }
    }

    #[test]
    fn character_array_scans_ignore_supplied_character_slot() {
        assert_eq!(
            run(
                "@SYSTEM_TITLE\nADDVOIDCHARA\nCFLAG:0:0 = 7\nPRINTVL SUMCARRAY(CFLAG:IDX():0, 0, 1)\nPRINTVL CMATCH(CFLAG:IDX():0, 7, 0, 1)\nRETURN\n@IDX\n#FUNCTION\nRETURNF 99\n"
            ),
            "7\n1\n"
        );
    }

    #[test]
    fn string_join_extreme_start_returns_fault() {
        let source = "#DIMS ITEMS, 2\n@SYSTEM_TITLE\nPRINTSL STRJOIN(ITEMS, \",\", -9223372036854775807 - 1)\nRETURN\n";
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "array.erb".into(),
                    text: source.into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        );
        assert!(
            matches!(vm.run(1_000), VmEvent::Fault { fault } if fault.code == "E_STRJOIN_RANGE")
        );
    }

    #[test]
    fn array_find_cache_is_bounded() {
        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "cache.erb".into(),
                    text: "@SYSTEM_TITLE\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        );
        for index in 0..=MAX_ARRAY_FIND_CACHE_ENTRIES {
            vm.cache_array_find_result(
                0,
                ArrayFindCacheKey {
                    prefix: vec![index as i64],
                    start: 0,
                    end: 1,
                    last: false,
                    complete: true,
                    comparison: ArrayFindComparison::Integer(index as i64),
                },
                index as i64,
            );
        }
        let entries = vm
            .array_find_cache
            .values()
            .map(|cache| cache.entries.len())
            .sum::<usize>();
        assert!(entries <= MAX_ARRAY_FIND_CACHE_ENTRIES);

        vm.cache_array_find_result(
            0,
            ArrayFindCacheKey {
                prefix: vec![0; MAX_ARRAY_FIND_CACHE_KEY_BYTES / size_of::<i64>() + 1],
                start: 0,
                end: 1,
                last: false,
                complete: true,
                comparison: ArrayFindComparison::Integer(0),
            },
            0,
        );
        assert_eq!(
            vm.array_find_cache
                .values()
                .map(|cache| cache.entries.len())
                .sum::<usize>(),
            entries
        );

        let mut vm = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "cache.erb".into(),
                    text: "@SYSTEM_TITLE\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        );
        for index in 0..600 {
            vm.cache_array_find_result(
                0,
                ArrayFindCacheKey {
                    prefix: vec![index; 1_000],
                    start: 0,
                    end: 1,
                    last: false,
                    complete: true,
                    comparison: ArrayFindComparison::Integer(index),
                },
                index,
            );
        }
        assert!(vm.array_find_cache_bytes <= MAX_ARRAY_FIND_CACHE_BYTES);
        assert!(vm.array_find_cache_entries < 600);
    }
}
