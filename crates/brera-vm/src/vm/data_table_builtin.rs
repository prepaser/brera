use super::xml_builtin::strict_xml_text;
use super::*;
use brera_core::EraString;

const MAX_DATA_TABLE_QUERY_CACHE_ENTRIES: usize = 1_024;
const MAX_DATA_TABLE_QUERY_CACHE_BYTES: usize = 8 * 1024 * 1024;
const MAX_DATA_TABLE_CACHE_ENTRIES: usize = 64;
const MAX_DATA_TABLE_CACHE_KEY_BYTES: usize = 256 * 1024;

fn data_table_cache_key_bytes(name: &EraString) -> usize {
    crate::data_table::era_string_allocation_bytes(name)
        .unwrap_or(usize::MAX)
        .saturating_add(64)
}

fn data_table_query_cache_entry_bytes(
    key: &(EraString, String, String),
    plan: &crate::data_table_query::DataTableQueryPlan,
) -> usize {
    key.0
        .utf16_len()
        .saturating_mul(2)
        .saturating_add(key.1.capacity())
        .saturating_add(key.2.capacity())
        .saturating_add(plan.memory_bytes())
}

fn float_to_i64(value: f64) -> Option<i64> {
    const UPPER: f64 = 9_223_372_036_854_775_808.0;
    if !value.is_finite() || value < i64::MIN as f64 || value >= UPPER {
        return None;
    }
    let floor = value.floor();
    let fraction = value - floor;
    let rounded = if fraction < 0.5 {
        floor
    } else if fraction > 0.5 || floor.rem_euclid(2.0) != 0.0 {
        floor + 1.0
    } else {
        floor
    };
    (rounded >= i64::MIN as f64 && rounded < UPPER).then_some(rounded as i64)
}

fn uses_icu_data_table_semantics(id: u32, args: &[Value], table: &DataTable) -> bool {
    let unique_check = matches!(
        id,
        builtin_id::DT_NOCASE
            | builtin_id::DT_ROW_ADD
            | builtin_id::DT_ROW_SET
            | builtin_id::DT_CELL_SET
    ) && table.has_string_unique_constraint();
    let nocase = id == builtin_id::DT_NOCASE
        && table
            .columns
            .iter()
            .any(|column| column.kind == DataKind::String);
    let lookup_uses_collation = match id {
        builtin_id::DT_COLUMN_ADD | builtin_id::DT_COLUMN_EXIST | builtin_id::DT_COLUMN_REMOVE => {
            args.get(1)
                .is_some_and(|name| table.column_lookup_uses_collation(&name.as_string()))
        }
        builtin_id::DT_CELL_GET
        | builtin_id::DT_CELL_GETS
        | builtin_id::DT_CELL_ISNULL
        | builtin_id::DT_CELL_SET => args
            .get(2)
            .is_some_and(|name| table.column_lookup_uses_collation(&name.as_string())),
        builtin_id::DT_ROW_ADD => args
            .iter()
            .skip(1)
            .step_by(2)
            .any(|name| table.column_lookup_uses_collation(&name.as_string())),
        builtin_id::DT_ROW_SET => args
            .iter()
            .skip(2)
            .step_by(2)
            .any(|name| table.column_lookup_uses_collation(&name.as_string())),
        _ => false,
    };
    unique_check || nocase || lookup_uses_collation
}

pub(super) fn data_row_values(args: &[Value], start: usize) -> Option<Vec<(EraString, DataValue)>> {
    args[start..]
        .chunks_exact(2)
        .map(|pair| {
            let value = match &pair[1] {
                Value::Int(value) => DataValue::Int(*value),
                Value::Text(value) => DataValue::String(value.clone()),
                Value::Empty => return None,
            };
            Some((pair[0].as_era_string(), value))
        })
        .collect()
}

pub(super) enum DataTableCellSetPreflight {
    Value(i64),
    Capture(u64, ValueType),
}

type DataTableBudget = (usize, usize, usize);

fn add_data_table_budget(left: DataTableBudget, right: DataTableBudget) -> Option<DataTableBudget> {
    Some((
        left.0.checked_add(right.0)?,
        left.1.checked_add(right.1)?,
        left.2.checked_add(right.2)?,
    ))
}

fn subtract_data_table_budget(
    left: DataTableBudget,
    right: DataTableBudget,
) -> Option<DataTableBudget> {
    Some((
        left.0.checked_sub(right.0)?,
        left.1.checked_sub(right.1)?,
        left.2.checked_sub(right.2)?,
    ))
}

fn data_table_budget_fits((rows, cells, bytes): DataTableBudget) -> bool {
    rows <= super::persistence::MAX_SNAPSHOT_TABLE_ROWS
        && cells <= super::persistence::MAX_SNAPSHOT_TABLE_CELLS
        && bytes <= super::persistence::MAX_SNAPSHOT_TABLE_BYTES
}

impl Vm {
    fn current_data_table_budget(&self) -> Option<DataTableBudget> {
        add_data_table_budget(
            super::persistence::data_table_current_budget(
                &self.data.data_tables,
                &self.data.retired_data_tables,
            )?,
            super::persistence::data_table_capture_budget(&self.data_table_row_captures)?,
        )
    }

    fn projected_data_table_detachment_budget(
        &self,
        name: &EraString,
        generation: Option<u64>,
        ids: Option<&HashSet<i64>>,
        budget: DataTableBudget,
    ) -> Option<DataTableBudget> {
        let table = self.data_table_for_generation(name, generation)?;
        let generation = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        let mut projected = subtract_data_table_budget(budget, table.removed_row_budget(ids)?)?;
        for capture in self.data_table_row_captures.values() {
            if capture.name != *name
                || Some(capture.generation) != generation
                || capture.detached.is_some()
                || ids.is_some_and(|ids| !ids.contains(&capture.id))
            {
                continue;
            }
            let row = table.row_by_id(capture.id)?;
            projected =
                add_data_table_budget(projected, (1, row.values.len(), row.allocation_bytes()?))?;
        }
        Some(projected)
    }

    fn detach_data_table_rows(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        ids: Option<&HashSet<i64>>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let generation = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        let Some(generation) = generation else {
            return Ok(());
        };
        let captures = self
            .data_table_row_captures
            .iter()
            .filter_map(|(&token, capture)| {
                (capture.name == *name
                    && capture.generation == generation
                    && capture.detached.is_none()
                    && ids.is_none_or(|ids| ids.contains(&capture.id)))
                .then_some((token, capture.id))
            })
            .collect::<Vec<_>>();
        if captures.is_empty() {
            return Ok(());
        }
        let projected = self.current_data_table_budget().and_then(|budget| {
            self.projected_data_table_detachment_budget(name, Some(generation), ids, budget)
        });
        if !projected.is_some_and(data_table_budget_fits) {
            return Err(self.data_table_fault(
                "DataTable row capture",
                DataTableError::Budget,
                span,
            ));
        }
        let table = self
            .data_table_for_generation(name, Some(generation))
            .ok_or_else(|| self.fault("E_DT_TABLE", "captured DataTable is missing", span))?;
        let detached = captures
            .into_iter()
            .map(|(token, id)| table.row_by_id(id).cloned().map(|row| (token, row)))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| self.fault("E_DT_ROW", "captured DataTable row is missing", span))?;
        for (token, row) in detached {
            self.data_table_row_captures
                .get_mut(&token)
                .expect("capture is present")
                .detached = Some(row);
        }
        self.data_table_sibling_cache = None;
        Ok(())
    }

    pub(super) fn preflight_data_table_clears(
        &self,
        names: &[String],
        span: Span,
    ) -> Result<(), VmEvent> {
        if self.data_table_row_captures.is_empty() {
            return Ok(());
        }
        let mut budget = self.current_data_table_budget().ok_or_else(|| {
            self.data_table_fault("DataTable row capture", DataTableError::Budget, span)
        })?;
        let mut seen = HashSet::new();
        for name in names {
            let name = EraString::from(name.as_str());
            if !seen.insert(name.clone()) || !self.data.data_tables.contains_key(&name) {
                continue;
            }
            budget = self
                .projected_data_table_detachment_budget(&name, None, None, budget)
                .ok_or_else(|| {
                    self.data_table_fault("DataTable row capture", DataTableError::Budget, span)
                })?;
            if !data_table_budget_fits(budget) {
                return Err(self.data_table_fault(
                    "DataTable row capture",
                    DataTableError::Budget,
                    span,
                ));
            }
        }
        Ok(())
    }

    pub(super) fn clear_data_table_rows(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        span: Span,
    ) -> Result<bool, VmEvent> {
        if self.data_table_for_generation(name, generation).is_none() {
            return Ok(false);
        }
        self.detach_data_table_rows(name, generation, None, span)?;
        self.data_table_for_generation_mut(name, generation)
            .expect("table existence checked")
            .clear_rows();
        Ok(true)
    }

    pub(super) fn capture_data_table_row(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        row: i64,
        as_id: bool,
        span: Span,
    ) -> Result<Option<u64>, VmEvent> {
        let generation = match generation.or_else(|| self.capture_data_table_generation(name)) {
            Some(generation) => generation,
            None => return Ok(None),
        };
        let id = match self.data_table_row_id_at(name, Some(generation), row, as_id) {
            Some(id) => id,
            None => return Ok(None),
        };
        if self.data_table_row_captures.len()
            >= super::persistence::MAX_SNAPSHOT_PENDING_EXPRESSIONS
        {
            return Err(self.data_table_fault(
                "DataTable row capture",
                DataTableError::Budget,
                span,
            ));
        }
        let token = self
            .next_data_table_row_capture
            .checked_add(1)
            .ok_or_else(|| {
                self.data_table_fault("DataTable row capture", DataTableError::Budget, span)
            })?;
        let capture = DataTableRowCapture {
            name: name.clone(),
            generation,
            id,
            detached: None,
        };
        let extra = std::mem::size_of::<(u64, DataTableRowCapture)>().checked_add(
            crate::data_table::era_string_allocation_bytes(name).unwrap_or(usize::MAX),
        );
        if !extra.is_some_and(|extra| self.can_capture_data_table_row(name, generation, extra)) {
            return Err(self.data_table_fault(
                "DataTable row capture",
                DataTableError::Budget,
                span,
            ));
        }
        self.data_table_row_captures.insert(token, capture);
        self.next_data_table_row_capture = token;
        Ok(Some(token))
    }

    fn can_capture_data_table_row(
        &mut self,
        name: &EraString,
        generation: u64,
        extra: usize,
    ) -> bool {
        let Some((mut rows, mut cells, _)) =
            super::persistence::data_table_capture_budget(&self.data_table_row_captures)
        else {
            return false;
        };
        for table in self
            .data
            .data_tables
            .values()
            .chain(self.data.retired_data_tables.values())
        {
            let Some(next_rows) = rows.checked_add(table.rows.len()) else {
                return false;
            };
            let Some(next_cells) = table
                .rows
                .len()
                .checked_mul(table.columns.len())
                .and_then(|count| cells.checked_add(count))
            else {
                return false;
            };
            rows = next_rows;
            cells = next_cells;
        }
        if rows > super::persistence::MAX_SNAPSHOT_TABLE_ROWS
            || cells > super::persistence::MAX_SNAPSHOT_TABLE_CELLS
        {
            return false;
        }
        let Some(bytes) = self.cached_data_table_allocation(name, Some(generation)) else {
            return false;
        };
        let limit = self.data_table_allocation_limit(name, Some(generation));
        bytes.checked_add(extra).is_some_and(|bytes| bytes <= limit)
    }

    fn cached_data_table_allocation(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<usize> {
        let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        if let Some(bytes) = self.lookup_data_table_allocation(name, key) {
            return Some(bytes);
        }
        let bytes = self
            .data_table_for_generation(name, generation)?
            .allocation_bytes()?;
        self.retain_data_table_allocation(name.clone(), key, bytes);
        Some(bytes)
    }

    fn lookup_data_table_allocation(
        &self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<usize> {
        self.data_table_append_allocation
            .iter()
            .chain(&self.data_table_append_allocation_lru)
            .find(|(cached_name, cached_generation, _)| {
                cached_name == name && *cached_generation == generation
            })
            .map(|(_, _, bytes)| *bytes)
    }

    pub(super) fn take_data_table_allocation(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<usize> {
        if self.data_table_append_allocation.as_ref().is_some_and(
            |(cached_name, cached_generation, _)| {
                cached_name == name && *cached_generation == generation
            },
        ) {
            return self
                .data_table_append_allocation
                .take()
                .map(|(_, _, bytes)| bytes);
        }
        let index = self.data_table_append_allocation_lru.iter().position(
            |(cached_name, cached_generation, _)| {
                cached_name == name && *cached_generation == generation
            },
        )?;
        Some(self.data_table_append_allocation_lru.remove(index).2)
    }

    pub(super) fn retain_data_table_allocation(
        &mut self,
        name: EraString,
        generation: Option<u64>,
        bytes: usize,
    ) {
        self.data_table_append_allocation_lru
            .retain(|(cached_name, cached_generation, _)| {
                *cached_name != name || *cached_generation != generation
            });
        if let Some(previous) = self.data_table_append_allocation.take()
            && (previous.0 != name || previous.1 != generation)
        {
            self.data_table_append_allocation_lru.push(previous);
        }
        self.data_table_append_allocation = Some((name, generation, bytes));
        while self.data_table_append_allocation_lru.len() >= MAX_DATA_TABLE_CACHE_ENTRIES
            || self
                .data_table_append_allocation_lru
                .iter()
                .fold(0_usize, |total, entry| {
                    total.saturating_add(data_table_cache_key_bytes(&entry.0))
                })
                > MAX_DATA_TABLE_CACHE_KEY_BYTES
        {
            self.data_table_append_allocation_lru.remove(0);
        }
    }

    fn invalidate_data_table_allocation(&mut self, name: &EraString, generation: Option<u64>) {
        if self.data_table_append_allocation.as_ref().is_some_and(
            |(cached_name, cached_generation, _)| {
                cached_name == name && *cached_generation == generation
            },
        ) {
            self.data_table_append_allocation = None;
        }
        self.data_table_append_allocation_lru
            .retain(|(cached_name, cached_generation, _)| {
                cached_name != name || *cached_generation != generation
            });
    }

    fn invalidate_data_table_query_cache(&mut self, name: &EraString) {
        self.data_table_query_cache
            .retain(|(cached_name, _, _), _| cached_name != name);
    }

    fn invalidate_data_table_query_for_generation(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) {
        if generation.is_none_or(|id| self.data.data_table_generations.get(name) == Some(&id)) {
            self.invalidate_data_table_query_cache(name);
        }
    }

    fn invalidate_data_table_index(&mut self, name: &EraString, generation: Option<u64>) {
        if self
            .data_table_index_cache
            .as_ref()
            .is_some_and(|(cached, cached_generation, _)| {
                cached == name && *cached_generation == generation
            })
        {
            self.data_table_index_cache = None;
        }
        self.data_table_index_cache_lru
            .retain(|(cached, cached_generation, _)| {
                cached != name || *cached_generation != generation
            });
    }

    fn invalidate_data_table_lifecycle(&mut self, name: &EraString, generation: Option<u64>) {
        self.invalidate_data_table_allocation(name, generation);
        self.invalidate_data_table_index(name, generation);
        self.data_table_sibling_cache = None;
        self.invalidate_data_table_query_cache(name);
    }

    pub(super) fn release_data_table_row_capture(&mut self, token: u64) {
        self.data_table_row_captures.remove(&token);
    }

    fn detached_data_table_row_count(&self, name: &EraString, generation: Option<u64>) -> usize {
        let generation = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        self.data_table_row_captures
            .values()
            .filter(|capture| {
                capture.name == *name
                    && Some(capture.generation) == generation
                    && capture.detached.is_some()
            })
            .count()
    }

    fn update_detached_data_table_columns(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        removed: Option<usize>,
    ) {
        let generation = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        for capture in self.data_table_row_captures.values_mut() {
            if capture.name != *name || Some(capture.generation) != generation {
                continue;
            }
            let Some(row) = &mut capture.detached else {
                continue;
            };
            if let Some(index) = removed {
                row.values.remove(index);
            } else {
                row.values.push(None);
            }
        }
        self.data_table_sibling_cache = None;
    }

    pub(super) fn preflight_data_table_cell_set(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        selector: (i64, bool),
        column: &EraString,
        value_type: Option<ValueType>,
        span: Span,
    ) -> Result<DataTableCellSetPreflight, VmEvent> {
        let (row, as_id) = selector;
        if self
            .data_table_for_generation(name, generation)
            .is_some_and(|table| {
                table.has_string_unique_constraint()
                    || column
                        .as_str()
                        .is_some_and(|column| table.column_lookup_uses_collation(column))
            })
        {
            self.record_approximation("DT_CELL_SET", "icu-root-collation", span);
        }
        let is_id = match column {
            EraString::Utf8(name) => name.eq_ignore_ascii_case("id"),
            EraString::Utf16(units) => matches!(units.as_slice(), [0x49 | 0x69, 0x44 | 0x64]),
        };
        if is_id {
            return Ok(DataTableCellSetPreflight::Value(0));
        }
        if self.data_table_for_generation(name, generation).is_none() {
            return Ok(DataTableCellSetPreflight::Value(-1));
        }
        if self
            .data_table_row_id_at(name, generation, row, as_id)
            .is_none()
        {
            return Ok(DataTableCellSetPreflight::Value(-3));
        }
        let table = self
            .data_table_for_generation(name, generation)
            .expect("table existence checked");
        let Some(index) = table.column_index_era(column) else {
            return Ok(DataTableCellSetPreflight::Value(-3));
        };
        let expected = if table.columns[index].kind == DataKind::String {
            ValueType::String
        } else {
            ValueType::Integer
        };
        if value_type.is_some_and(|kind| kind != expected) {
            return Ok(DataTableCellSetPreflight::Value(-2));
        }
        let token = self
            .capture_data_table_row(name, generation, row, as_id, span)?
            .expect("row existence checked");
        Ok(DataTableCellSetPreflight::Capture(token, expected))
    }

    pub(super) fn validate_data_table_row_column(
        &self,
        name: &EraString,
        generation: Option<u64>,
        column: &EraString,
        value_type: Option<ValueType>,
        builtin: &str,
        span: Span,
    ) -> Result<ValueType, VmEvent> {
        let table = self
            .data_table_for_generation(name, generation)
            .ok_or_else(|| self.fault("E_DT_TABLE", "captured DataTable is missing", span))?;
        let kind = table
            .writable_column_kind(column)
            .map_err(|error| self.data_table_fault(builtin, error, span))?;
        let expected = if kind == DataKind::String {
            ValueType::String
        } else {
            ValueType::Integer
        };
        if value_type.is_some_and(|value_type| value_type != expected) {
            return Err(self.data_table_fault(builtin, DataTableError::Type, span));
        }
        Ok(expected)
    }

    pub(super) fn set_captured_data_table_cell(
        &mut self,
        token: u64,
        column: &EraString,
        value: Option<&DataValue>,
    ) -> Result<(), DataTableError> {
        let capture = self
            .data_table_row_captures
            .get(&token)
            .ok_or(DataTableError::MissingRow)?;
        let name = capture.name.clone();
        let generation = Some(capture.generation);
        let id = capture.id;
        if capture.detached.is_none() {
            let table = self
                .data_table_for_generation(&name, generation)
                .ok_or(DataTableError::MissingRow)?;
            let kind = table.writable_column_kind(column)?;
            let converted = match (kind, value) {
                (DataKind::String, Some(DataValue::Int(_)))
                | (
                    DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64,
                    Some(DataValue::String(_)),
                ) => Some(table.prepare_detached_cell(column, value)?.1),
                _ => None,
            };
            let value = converted.as_ref().map_or(value, Option::as_ref);
            return self.set_data_table_cell_cached(&name, generation, id, true, column, value);
        }
        let (index, converted) = self
            .data_table_for_generation(&name, generation)
            .ok_or(DataTableError::MissingRow)?
            .prepare_detached_cell(column, value)?;
        let row = self
            .data_table_row_captures
            .get(&token)
            .and_then(|capture| capture.detached.as_ref())
            .ok_or(DataTableError::MissingRow)?;
        let old = row.values.get(index).ok_or(DataTableError::MissingColumn)?;
        let before = crate::data_table::data_value_allocation_bytes(old.as_ref())
            .ok_or(DataTableError::Budget)?;
        let after = crate::data_table::data_value_allocation_bytes(converted.as_ref())
            .ok_or(DataTableError::Budget)?;
        let budget = self
            .current_data_table_budget()
            .ok_or(DataTableError::Budget)?;
        let bytes = budget
            .2
            .checked_sub(before)
            .and_then(|bytes| bytes.checked_add(after))
            .ok_or(DataTableError::Budget)?;
        if !data_table_budget_fits((budget.0, budget.1, bytes)) {
            return Err(DataTableError::Budget);
        }
        self.data_table_row_captures
            .get_mut(&token)
            .expect("capture is present")
            .detached
            .as_mut()
            .expect("row is detached")
            .values[index] = converted;
        self.data_table_sibling_cache = None;
        Ok(())
    }

    fn set_data_table_cell_cached(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        row: i64,
        as_id: bool,
        column: &EraString,
        value: Option<&DataValue>,
    ) -> Result<(), DataTableError> {
        if column
            .as_str()
            .is_some_and(|column| column.eq_ignore_ascii_case("id"))
        {
            return Err(DataTableError::IdColumn);
        }
        let limit = self.data_table_allocation_limit(name, generation);
        let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        let mut allocation_bytes = self.take_data_table_allocation(name, key);
        let mut index = self.take_data_table_index(name, generation);
        let row = self
            .data_table_for_generation(name, generation)
            .and_then(|table| {
                if as_id {
                    index.row_index(table, row)
                } else {
                    usize::try_from(row)
                        .ok()
                        .filter(|&row| row < table.rows.len())
                }
            });
        let result = match row {
            Some(row) => self
                .data_table_for_generation_mut(name, generation)
                .ok_or(DataTableError::MissingRow)?
                .set_cell_at_with_limit_indexed(
                    row,
                    column,
                    value,
                    limit,
                    &mut allocation_bytes,
                    Some(&mut index),
                ),
            None => Err(DataTableError::MissingRow),
        };
        self.retain_data_table_index(name.clone(), generation, index);
        if let Some(bytes) = allocation_bytes {
            self.retain_data_table_allocation(name.clone(), key, bytes);
        }
        result
    }

    fn allocate_data_table_generation(&mut self, name: &EraString) -> u64 {
        self.invalidate_data_table_lifecycle(name, None);
        let generation = self.data.data_table_next_generation.max(1);
        self.data.data_table_next_generation = generation.saturating_add(1).max(1);
        self.data
            .data_table_generations
            .insert(name.clone(), generation);
        generation
    }

    pub(super) fn capture_data_table_generation(&mut self, name: &EraString) -> Option<u64> {
        if !self.data.data_tables.contains_key(name) {
            return None;
        }
        Some(
            self.data
                .data_table_generations
                .get(name)
                .copied()
                .unwrap_or_else(|| self.allocate_data_table_generation(name)),
        )
    }

    fn retire_data_table(&mut self, name: &EraString) -> Option<u64> {
        let generation = self
            .data
            .data_table_generations
            .get(name)
            .copied()
            .or_else(|| self.capture_data_table_generation(name));
        self.invalidate_data_table_lifecycle(name, generation);
        let table = self.data.data_tables.shift_remove(name)?;
        self.data.data_table_generations.shift_remove(name);
        if let Some(generation) = generation {
            let (_, tables) = self.receiver_generation_references();
            if tables.contains(&generation) {
                self.data.retired_data_tables.insert(generation, table);
            }
        }
        Some(generation.unwrap_or_default())
    }

    pub(super) fn replace_data_table(&mut self, name: EraString, table: DataTable) {
        self.retire_data_table(&name);
        self.data.data_tables.insert(name.clone(), table);
        self.allocate_data_table_generation(&name);
    }

    pub(super) fn data_table_for_generation(
        &self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<&DataTable> {
        match generation {
            Some(generation)
                if self.data.data_table_generations.get(name).copied() != Some(generation) =>
            {
                self.data.retired_data_tables.get(&generation)
            }
            _ => self.data.data_tables.get(name),
        }
    }

    pub(super) fn data_table_for_generation_mut(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> Option<&mut DataTable> {
        let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        self.invalidate_data_table_allocation(name, key);
        self.invalidate_data_table_index(name, key);
        if self
            .data_table_sibling_cache
            .as_ref()
            .is_some_and(|(cached_name, cached, _)| cached_name != name || *cached != key)
        {
            self.data_table_sibling_cache = None;
        }
        match generation {
            Some(generation)
                if self.data.data_table_generations.get(name).copied() != Some(generation) =>
            {
                self.data.retired_data_tables.get_mut(&generation)
            }
            _ => self.data.data_tables.get_mut(name),
        }
    }

    pub(super) fn data_table_allocation_limit(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> usize {
        let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        let sibling_limit = if let Some((cached_name, cached_generation, limit)) =
            &self.data_table_sibling_cache
            && cached_name == name
            && *cached_generation == key
        {
            *limit
        } else {
            let limit = (|| {
                let retired_generation = generation.filter(|generation| {
                    self.data.data_table_generations.get(name).copied() != Some(*generation)
                });
                let mut used = if retired_generation.is_some() {
                    0
                } else {
                    name.utf16_len().checked_mul(2)?
                };
                for (other_name, table) in &self.data.data_tables {
                    if retired_generation.is_none() && other_name == name {
                        continue;
                    }
                    let other_generation =
                        self.data.data_table_generations.get(other_name).copied();
                    let bytes = self
                        .lookup_data_table_allocation(other_name, other_generation)
                        .or_else(|| table.allocation_bytes())?;
                    used = used
                        .checked_add(other_name.utf16_len().checked_mul(2)?)?
                        .checked_add(bytes)?;
                }
                for (other_generation, table) in &self.data.retired_data_tables {
                    if Some(*other_generation) == retired_generation {
                        continue;
                    }
                    let bytes = self
                        .data_table_append_allocation
                        .iter()
                        .chain(&self.data_table_append_allocation_lru)
                        .find(|(_, generation, _)| *generation == Some(*other_generation))
                        .map(|(_, _, bytes)| *bytes)
                        .or_else(|| table.allocation_bytes())?;
                    used = used.checked_add(bytes)?;
                }
                super::persistence::MAX_SNAPSHOT_TABLE_BYTES.checked_sub(used)
            })()
            .unwrap_or(0);
            self.data_table_sibling_cache = Some((name.clone(), key, limit));
            limit
        };
        let capture_bytes =
            super::persistence::data_table_capture_budget(&self.data_table_row_captures)
                .map_or(usize::MAX, |(_, _, bytes)| bytes);
        sibling_limit.saturating_sub(capture_bytes)
    }

    fn take_data_table_index(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
    ) -> crate::data_table::DataTableIndexCache {
        let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
        if self
            .data_table_index_cache
            .as_ref()
            .is_some_and(|(cached_name, cached, _)| cached_name == name && *cached == key)
        {
            return self.data_table_index_cache.take().expect("cache present").2;
        }
        if let Some(index) = self
            .data_table_index_cache_lru
            .iter()
            .position(|(cached_name, cached, _)| cached_name == name && *cached == key)
        {
            return self.data_table_index_cache_lru.remove(index).2;
        }
        crate::data_table::DataTableIndexCache::default()
    }

    fn retain_data_table_index(
        &mut self,
        name: EraString,
        generation: Option<u64>,
        index: crate::data_table::DataTableIndexCache,
    ) {
        let key = generation.or_else(|| self.data.data_table_generations.get(&name).copied());
        self.data_table_index_cache_lru
            .retain(|(cached_name, cached, _)| *cached_name != name || *cached != key);
        if let Some(previous) = self.data_table_index_cache.take()
            && (previous.0 != name || previous.1 != key)
        {
            self.data_table_index_cache_lru.push(previous);
        }
        self.data_table_index_cache = Some((name, key, index));
        loop {
            let mut ids = 0_usize;
            let mut unique = 0_usize;
            let mut keys = 0_usize;
            for (name, _, index) in self
                .data_table_index_cache
                .iter()
                .chain(&self.data_table_index_cache_lru)
            {
                let (index_ids, index_unique) = index.estimated_bytes();
                ids = ids.saturating_add(index_ids);
                unique = unique.saturating_add(index_unique);
                keys = keys.saturating_add(data_table_cache_key_bytes(name));
            }
            if self.data_table_index_cache_lru.is_empty()
                || (self.data_table_index_cache_lru.len() < MAX_DATA_TABLE_CACHE_ENTRIES
                    && ids <= crate::data_table::MAX_INDEX_BYTES
                    && unique <= crate::data_table::MAX_INDEX_BYTES
                    && keys <= MAX_DATA_TABLE_CACHE_KEY_BYTES)
            {
                break;
            }
            self.data_table_index_cache_lru.remove(0);
        }
    }

    fn data_table_row_id_at(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        row: i64,
        as_id: bool,
    ) -> Option<i64> {
        if !as_id {
            return self
                .data_table_for_generation(name, generation)?
                .row_id_at(row, false);
        }
        let mut index = self.take_data_table_index(name, generation);
        let found = self
            .data_table_for_generation(name, generation)
            .and_then(|table| index.row_index(table, row))
            .is_some();
        self.retain_data_table_index(name.clone(), generation, index);
        found.then_some(row)
    }

    fn data_table_cell_by_id(
        &mut self,
        name: &EraString,
        generation: Option<u64>,
        id: i64,
        column: &EraString,
    ) -> Option<Option<DataValue>> {
        let mut index = self.take_data_table_index(name, generation);
        let result = self
            .data_table_for_generation(name, generation)
            .and_then(|table| {
                let row = index.row_index(table, id)?;
                table
                    .cell_era(i64::try_from(row).ok()?, column, false)
                    .cloned()
            });
        self.retain_data_table_index(name.clone(), generation, index);
        result
    }

    pub(super) fn eval_data_table_builtin(
        &mut self,
        id: u32,
        args: &[Value],
        name: &str,
        span: Span,
    ) -> Option<Result<Value, VmEvent>> {
        self.eval_data_table_builtin_with_generation(id, args, name, span, None)
    }

    pub(super) fn eval_data_table_builtin_with_generation(
        &mut self,
        id: u32,
        args: &[Value],
        name: &str,
        span: Span,
        captured_generation: Option<u64>,
    ) -> Option<Result<Value, VmEvent>> {
        if !matches!(
            id,
            builtin_id::DT_CREATE
                | builtin_id::DT_EXIST
                | builtin_id::DT_RELEASE
                | builtin_id::DT_CLEAR
                | builtin_id::DT_NOCASE
                | builtin_id::DT_ROW_LENGTH
                | builtin_id::DT_COLUMN_LENGTH
                | builtin_id::DT_COLUMN_ADD
                | builtin_id::DT_COLUMN_EXIST
                | builtin_id::DT_COLUMN_NAMES
                | builtin_id::DT_COLUMN_REMOVE
                | builtin_id::DT_ROW_ADD
                | builtin_id::DT_ROW_SET
                | builtin_id::DT_ROW_REMOVE
                | builtin_id::DT_CELL_GET
                | builtin_id::DT_CELL_GETS
                | builtin_id::DT_CELL_ISNULL
                | builtin_id::DT_CELL_SET
                | builtin_id::DT_FROMXML
        ) {
            return None;
        }
        if let Some(table_name) = args.first().map(Value::as_era_string)
            && self
                .data_table_for_generation(&table_name, captured_generation)
                .is_some_and(|table| uses_icu_data_table_semantics(id, args, table))
        {
            self.record_approximation(name, "icu-root-collation", span);
        }
        let int = |index: usize| args.get(index).map_or(0, Value::as_int);
        let table_key = |index: usize| {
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
        Some((|| -> Result<Value, VmEvent> {
            match id {
                builtin_id::DT_CREATE => {
                    arity!(1, 1)?;
                    let name = table_key(0);
                    if self.data.data_tables.contains_key(&name)
                        || self.data.data_tables.len() + self.data.retired_data_tables.len()
                            >= super::persistence::MAX_SNAPSHOT_TABLES
                    {
                        Ok(Value::Int(0))
                    } else {
                        let table = DataTable::new();
                        let Some((_, rows, cells, bytes)) =
                            super::persistence::data_table_snapshot_budget_after_replace_with_retired(
                                &self.data.data_tables,
                                &self.data.retired_data_tables,
                                &name,
                                &table,
                                false,
                            )
                        else {
                            return Ok(Value::Int(0));
                        };
                        let projected = super::persistence::data_table_capture_budget(
                            &self.data_table_row_captures,
                        )
                        .and_then(|captures| add_data_table_budget((rows, cells, bytes), captures));
                        if !projected.is_some_and(data_table_budget_fits) {
                            return Ok(Value::Int(0));
                        }
                        self.data.data_tables.insert(name.clone(), table);
                        self.allocate_data_table_generation(&name);
                        Ok(Value::Int(1))
                    }
                }
                builtin_id::DT_EXIST => {
                    arity!(1, 1)?;
                    Ok(Value::Int(i64::from(
                        self.data.data_tables.contains_key(&table_key(0)),
                    )))
                }
                builtin_id::DT_RELEASE => {
                    arity!(1, 1)?;
                    self.retire_data_table(&table_key(0));
                    Ok(Value::Int(1))
                }
                builtin_id::DT_CLEAR => {
                    arity!(1, 1)?;
                    let table_name = table_key(0);
                    Ok(Value::Int(
                        if self.clear_data_table_rows(&table_name, captured_generation, span)? {
                            1
                        } else {
                            -1
                        },
                    ))
                }
                builtin_id::DT_NOCASE => {
                    arity!(2, 2)?;
                    let table_name = table_key(0);
                    let Some(table) =
                        self.data_table_for_generation_mut(&table_name, captured_generation)
                    else {
                        return Ok(Value::Int(-1));
                    };
                    let previous = table.case_sensitive;
                    let changed = table.set_case_sensitive(int(1) == 0);
                    if previous != table.case_sensitive {
                        self.invalidate_data_table_query_for_generation(
                            &table_name,
                            captured_generation,
                        );
                    }
                    if changed {
                        Ok(Value::Int(1))
                    } else {
                        Err(self.data_table_fault(
                            "DT_NOCASE",
                            DataTableError::DuplicateValue,
                            span,
                        ))
                    }
                }
                builtin_id::DT_ROW_LENGTH => {
                    arity!(1, 1)?;
                    Ok(Value::Int(
                        self.data
                            .data_tables
                            .get(&table_key(0))
                            .map_or(-1, |table| table.rows.len() as i64),
                    ))
                }
                builtin_id::DT_COLUMN_LENGTH => {
                    arity!(1, 1)?;
                    Ok(Value::Int(
                        self.data
                            .data_tables
                            .get(&table_key(0))
                            .map_or(-1, |table| table.columns.len() as i64),
                    ))
                }
                builtin_id::DT_COLUMN_ADD => {
                    arity!(2, 4)?;
                    let table_name = table_key(0);
                    let detached_growth = self
                        .detached_data_table_row_count(&table_name, captured_generation)
                        .saturating_mul(std::mem::size_of::<Option<DataValue>>());
                    let allocation_limit = self
                        .data_table_allocation_limit(&table_name, captured_generation)
                        .saturating_sub(detached_growth);
                    let Some(table) =
                        self.data_table_for_generation_mut(&table_name, captured_generation)
                    else {
                        return Ok(Value::Int(-1));
                    };
                    let column_name = table_key(1);
                    if table.column_index_era(&column_name).is_some() {
                        return Ok(Value::Int(0));
                    }
                    let kind = match args.get(2) {
                        None => Some(DataKind::String),
                        Some(Value::Int(code)) => DataKind::from_code(*code),
                        Some(Value::Text(name)) => DataKind::from_name(&name.to_string_lossy()),
                        Some(Value::Empty) => None,
                    };
                    let Some(kind) = kind else {
                        return Err(self.fault(
                            "E_DT_TYPE",
                            "DT_COLUMN_ADD received an unsupported column type",
                            span,
                        ));
                    };
                    let nullable = args.get(3).is_none_or(Value::truthy);
                    if !nullable
                        && !table.rows.is_empty()
                        && !column_name
                            .as_str()
                            .is_some_and(|name| name.eq_ignore_ascii_case("id"))
                        && table.column_index_era(&column_name).is_none()
                    {
                        return Err(self.data_table_fault(
                            "DT_COLUMN_ADD",
                            DataTableError::Null,
                            span,
                        ));
                    }
                    let added = table.add_column_era_with_limit(
                        column_name,
                        kind,
                        nullable,
                        allocation_limit,
                    );
                    if added {
                        self.update_detached_data_table_columns(
                            &table_name,
                            captured_generation,
                            None,
                        );
                        self.invalidate_data_table_query_for_generation(
                            &table_name,
                            captured_generation,
                        );
                    }
                    Ok(Value::Int(i64::from(added)))
                }
                builtin_id::DT_COLUMN_EXIST => {
                    arity!(2, 2)?;
                    let table_name = table_key(0);
                    let Some(table) =
                        self.data_table_for_generation(&table_name, captured_generation)
                    else {
                        return Ok(Value::Int(-1));
                    };
                    Ok(Value::Int(
                        table
                            .column_index_era(&table_key(1))
                            .map_or(0, |index| table.columns[index].kind.code()),
                    ))
                }
                builtin_id::DT_COLUMN_NAMES => {
                    arity!(1, 1)?;
                    let Some(table) = self.data.data_tables.get(&table_key(0)) else {
                        return Ok(Value::Int(-1));
                    };
                    let names = table
                        .columns
                        .iter()
                        .map(|column| column.name.clone())
                        .collect::<Vec<_>>();
                    let written = self
                        .write_era_string_results(&names, None, span)
                        .map_err(|fault| VmEvent::Fault { fault })?;
                    if written != names.len() {
                        return Err(self.fault(
                            "E_DT_OUTPUT_RANGE",
                            "RESULTS is too small for DT_COLUMN_NAMES output",
                            span,
                        ));
                    }
                    Ok(Value::Int(names.len() as i64))
                }
                builtin_id::DT_COLUMN_REMOVE => {
                    arity!(2, 2)?;
                    let table_name = table_key(0);
                    let Some(table) =
                        self.data_table_for_generation_mut(&table_name, captured_generation)
                    else {
                        return Ok(Value::Int(-1));
                    };
                    let name = table_key(1);
                    let index = table.column_index_era(&name);
                    let removed = table.remove_column_era(&name);
                    if removed {
                        self.update_detached_data_table_columns(
                            &table_name,
                            captured_generation,
                            Some(index.expect("removed column has an index")),
                        );
                        self.invalidate_data_table_query_for_generation(
                            &table_name,
                            captured_generation,
                        );
                    }
                    Ok(Value::Int(i64::from(removed)))
                }
                builtin_id::DT_ROW_ADD => {
                    if args.is_empty() || args.len().is_multiple_of(2) {
                        return Err(self.fault(
                            "E_BUILTIN_ARITY",
                            "DT_ROW_ADD requires a table followed by column/value pairs",
                            span,
                        ));
                    }
                    let table_name = table_key(0);
                    if self
                        .data_table_for_generation(&table_name, captured_generation)
                        .is_none()
                    {
                        return Ok(Value::Int(-1));
                    }
                    let values = data_row_values(args, 1).ok_or_else(|| {
                        self.fault(
                            "E_DT_VALUE_TYPE",
                            "DT_ROW_ADD does not accept an empty column value",
                            span,
                        )
                    })?;
                    Err(self.suspend_data_table_row_add(
                        table_name,
                        values
                            .into_iter()
                            .map(|(name, value)| (name, Some(value)))
                            .collect(),
                        captured_generation,
                        span,
                    ))
                }
                builtin_id::DT_ROW_SET => {
                    if args.len() < 2 || !args.len().is_multiple_of(2) {
                        return Err(self.fault(
                            "E_BUILTIN_ARITY",
                            "DT_ROW_SET requires a table, id, and column/value pairs",
                            span,
                        ));
                    }
                    let table_name = table_key(0);
                    if self
                        .data_table_for_generation(&table_name, captured_generation)
                        .is_none()
                    {
                        return Ok(Value::Int(-1));
                    }
                    let values = data_row_values(args, 2).ok_or_else(|| {
                        self.fault(
                            "E_DT_VALUE_TYPE",
                            "DT_ROW_SET does not accept an empty column value",
                            span,
                        )
                    })?;
                    let allocation_limit =
                        self.data_table_allocation_limit(&table_name, captured_generation);
                    let row_id = int(1);
                    let table = self
                        .data_table_for_generation_mut(&table_name, captured_generation)
                        .expect("table existence checked");
                    let result = table.set_row_era_with_limit(row_id, &values, allocation_limit);
                    match result {
                        Ok(count) => Ok(Value::Int(count as i64)),
                        Err(DataTableError::MissingRow) => Ok(Value::Int(-2)),
                        Err(error) => Err(self.data_table_fault("DT_ROW_SET", error, span)),
                    }
                }
                builtin_id::DT_ROW_REMOVE => {
                    arity!(2, 2)?;
                    let table_name = table_key(0);
                    if self
                        .data_table_for_generation(&table_name, captured_generation)
                        .is_none()
                    {
                        return Ok(Value::Int(-1));
                    }
                    let row_id = int(1);
                    if !self.data_table_row_captures.is_empty() {
                        self.detach_data_table_rows(
                            &table_name,
                            captured_generation,
                            Some(&HashSet::from([row_id])),
                            span,
                        )?;
                    }
                    let table = self
                        .data_table_for_generation_mut(&table_name, captured_generation)
                        .expect("table existence checked");
                    let removed = table.remove_row(row_id);
                    Ok(Value::Int(i64::from(removed)))
                }
                builtin_id::DT_CELL_GET | builtin_id::DT_CELL_GETS | builtin_id::DT_CELL_ISNULL => {
                    arity!(3, 4)?;
                    let as_id = int(3) != 0;
                    let table_name = table_key(0);
                    if self
                        .data_table_for_generation(&table_name, captured_generation)
                        .is_none()
                    {
                        return Ok(match id {
                            builtin_id::DT_CELL_GETS => Value::String(String::new()),
                            builtin_id::DT_CELL_ISNULL => Value::Int(-1),
                            _ => Value::Int(0),
                        });
                    }
                    let column = table_key(2);
                    let cell = if as_id {
                        self.data_table_cell_by_id(
                            &table_name,
                            captured_generation,
                            int(1),
                            &column,
                        )
                    } else {
                        self.data_table_for_generation(&table_name, captured_generation)
                            .and_then(|table| table.cell_era(int(1), &column, false).cloned())
                    };
                    let Some(cell) = cell else {
                        return Ok(match id {
                            builtin_id::DT_CELL_GETS => Value::String(String::new()),
                            builtin_id::DT_CELL_ISNULL => Value::Int(-2),
                            _ => Value::Int(0),
                        });
                    };
                    match id {
                        builtin_id::DT_CELL_ISNULL => Ok(Value::Int(i64::from(cell.is_none()))),
                        builtin_id::DT_CELL_GET => match cell {
                            None => Ok(Value::Int(0)),
                            Some(DataValue::Int(value)) => Ok(Value::Int(value)),
                            Some(DataValue::Boolean(value)) => Ok(Value::Int(i64::from(value))),
                            Some(DataValue::Single(value)) => float_to_i64(f64::from(value.get()))
                                .map(Value::Int)
                                .ok_or_else(|| self.fault("E_DT_VALUE_TYPE", "DT_CELL_GET cannot convert the floating-point cell to an integer", span)),
                            Some(DataValue::Double(value)) => float_to_i64(value.get())
                                .map(Value::Int)
                                .ok_or_else(|| self.fault("E_DT_VALUE_TYPE", "DT_CELL_GET cannot convert the floating-point cell to an integer", span)),
                            Some(DataValue::Decimal(value)) => value.round_to_i64()
                                .map(Value::Int)
                                .ok_or_else(|| self.fault("E_DT_VALUE_TYPE", "DT_CELL_GET cannot convert the decimal cell to an integer", span)),
                            Some(DataValue::String(value)) => {
                                value.to_string_lossy().trim().parse().map(Value::Int).map_err(|_| {
                                    self.fault(
                                        "E_DT_VALUE_TYPE",
                                        "DT_CELL_GET cannot convert the string cell to an integer",
                                        span,
                                    )
                                })
                            }
                            Some(DataValue::DateTime(_)) => Err(self.fault(
                                "E_DT_VALUE_TYPE",
                                "DT_CELL_GET cannot convert the dateTime cell to an integer",
                                span,
                            )),
                        },
                        builtin_id::DT_CELL_GETS => match cell {
                            None => Ok(Value::String(String::new())),
                            Some(DataValue::String(value)) => Ok(Value::String(value)),
                            Some(_) if as_id => Err(self.fault(
                                "E_DT_VALUE_TYPE",
                                "DT_CELL_GETS cannot read a non-string cell by id",
                                span,
                            )),
                            Some(DataValue::Boolean(value)) => {
                                Ok(Value::String(if value {
                                    String::from("True")
                                } else {
                                    String::from("False")
                                }))
                            }
                            Some(DataValue::Int(value)) => {
                                Ok(Value::String(value.to_string()))
                            }
                            Some(DataValue::Single(value)) => Ok(Value::String(crate::data_table::format_single(value.get()))),
                            Some(DataValue::Double(value)) => Ok(Value::String(crate::data_table::format_double(value.get()))),
                            Some(DataValue::Decimal(value)) => Ok(Value::String(value.to_string())),
                            Some(DataValue::DateTime(value)) => {
                                value
                                    .to_dotnet_string()
                                    .map(Value::String)
                                    .ok_or_else(|| self.fault("E_DT_VALUE_TYPE", "DT_CELL_GETS cannot format the dateTime cell", span))
                            }
                        },
                        _ => unreachable!(),
                    }
                }
                builtin_id::DT_CELL_SET => {
                    arity!(3, 5)?;
                    let table_name = table_key(0);
                    if self
                        .data_table_for_generation(&table_name, captured_generation)
                        .is_none()
                    {
                        return Ok(Value::Int(-1));
                    }
                    let value = match args.get(3) {
                        Some(Value::Int(value)) => Some(DataValue::Int(*value)),
                        Some(Value::Text(value)) => Some(DataValue::String(value.clone())),
                        Some(Value::Empty) | None => None,
                    };
                    let row = int(1);
                    let column = table_key(2);
                    let as_id = int(4) != 0;
                    let result = self.set_data_table_cell_cached(
                        &table_name,
                        captured_generation,
                        row,
                        as_id,
                        &column,
                        value.as_ref(),
                    );
                    match result {
                        Ok(()) => Ok(Value::Int(1)),
                        Err(DataTableError::IdColumn) => Ok(Value::Int(0)),
                        Err(DataTableError::Type) => Ok(Value::Int(-2)),
                        Err(DataTableError::MissingRow | DataTableError::MissingColumn) => {
                            Ok(Value::Int(-3))
                        }
                        Err(error) => Err(self.data_table_fault("DT_CELL_SET", error, span)),
                    }
                }
                builtin_id::DT_FROMXML => {
                    arity!(3, 3)?;
                    self.record_approximation("DT_FROMXML", "canonical-datatable-xml", span);
                    let name = table_key(0);
                    let Some(name) = name.as_str() else {
                        return Ok(Value::Int(0));
                    };
                    let Ok(schema) = strict_xml_text(&args[1]) else {
                        return Ok(Value::Int(0));
                    };
                    let Ok(data) = strict_xml_text(&args[2]) else {
                        return Ok(Value::Int(0));
                    };
                    match data_table_from_xml(name, &schema, &data) {
                        Ok(table) => {
                            let key = EraString::from(name);
                            let (_, referenced_tables) = self.receiver_generation_references();
                            let preserve_old =
                                self.data.data_table_generations.get(&key).is_some_and(
                                    |generation| referenced_tables.contains(generation),
                                );
                            let Some((count, rows, cells, bytes)) =
                                super::persistence::data_table_snapshot_budget_after_replace_with_retired(
                                    &self.data.data_tables,
                                    &self.data.retired_data_tables,
                                    &key,
                                    &table,
                                    preserve_old,
                                )
                            else {
                                return Ok(Value::Int(0));
                            };
                            let projected = super::persistence::data_table_capture_budget(
                                &self.data_table_row_captures,
                            )
                            .and_then(|captures| {
                                add_data_table_budget((rows, cells, bytes), captures)
                            });
                            if count > super::persistence::MAX_SNAPSHOT_TABLES
                                || !projected.is_some_and(data_table_budget_fits)
                            {
                                return Ok(Value::Int(0));
                            }
                            if table.has_string_unique_constraint() {
                                self.record_approximation("DT_FROMXML", "icu-root-collation", span);
                            }
                            self.replace_data_table(key, table);
                            Ok(Value::Int(1))
                        }
                        Err(_) => Ok(Value::Int(0)),
                    }
                }
                _ => unreachable!("validated DataTable builtin id"),
            }
        })())
    }
    pub(super) fn data_table_fault(
        &self,
        builtin: &str,
        error: DataTableError,
        span: Span,
    ) -> VmEvent {
        let (code, message) = match error {
            DataTableError::Budget => (
                "E_DT_BUDGET",
                format!("{builtin} exceeded the DataTable allocation budget"),
            ),
            DataTableError::DuplicateId => (
                "E_DT_DUPLICATE_ID",
                format!("{builtin} received a duplicate DataTable TimePoint id"),
            ),
            DataTableError::DuplicateValue => (
                "E_DT_UNIQUE",
                format!("{builtin} would duplicate a unique DataTable constraint"),
            ),
            DataTableError::IdColumn => (
                "E_DT_ID_COLUMN",
                format!("{builtin} cannot modify the id column"),
            ),
            DataTableError::IdOverflow => (
                "E_DT_ID_OVERFLOW",
                format!("{builtin} exhausted DataTable row ids"),
            ),
            DataTableError::MissingColumn => (
                "E_DT_COLUMN",
                format!("{builtin} references a missing DataTable column"),
            ),
            DataTableError::Null => (
                "E_DT_NULL",
                format!("{builtin} left a non-null DataTable column empty"),
            ),
            DataTableError::Type => (
                "E_DT_VALUE_TYPE",
                format!("{builtin} value type does not match the DataTable column"),
            ),
            DataTableError::MissingRow => (
                "E_DT_ROW",
                format!("{builtin} references a missing DataTable row"),
            ),
        };
        self.fault(code, &message, span)
    }

    pub(super) fn continue_data_table_select_output(
        &mut self,
        machine: &mut ExpressionMachine,
        receiver: (EraString, Option<u64>),
        filter: Option<String>,
        sort: Option<String>,
        output: Option<VariableTarget>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (name, generation) = receiver;
        let count = self.finish_data_table_select_with_generation(
            &name,
            filter.as_deref(),
            sort.as_deref(),
            output.map(|output| (output.variable, Vec::new())),
            generation,
            span,
        )?;
        machine
            .push_value(Value::Int(count))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }

    pub(super) fn finish_data_table_column_names(
        &mut self,
        name: &EraString,
        output: Option<VariableId>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let Some(table) = self.data.data_tables.get(name) else {
            return Ok(-1);
        };
        let names = table
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>();
        let written = self
            .write_era_string_results(&names, output, span)
            .map_err(|fault| VmEvent::Fault { fault })?;
        if written != names.len() {
            return Err(self.fault(
                "E_DT_OUTPUT_RANGE",
                "DT_COLUMN_NAMES output array is too small",
                span,
            ));
        }
        Ok(names.len() as i64)
    }

    pub(super) fn finish_data_table_row_remove_with_generation(
        &mut self,
        name: &EraString,
        ids: VariableId,
        count: i64,
        generation: Option<u64>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        if self.data_table_for_generation(name, generation).is_none() {
            return Ok(-1);
        }
        let count = i64::from(count as i32);
        if count <= 0 {
            return Ok(0);
        }
        let target =
            self.resolve_mutable_array_slice_values(ids, Vec::new(), "DT_ROW_REMOVE", span)?;
        let Some(layout) = self.resolved_layout(target.variable) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid DT_ROW_REMOVE id array", span));
        };
        if layout.value_type != ValueType::Integer {
            return Err(self.fault(
                "E_DT_ROW_REMOVE_TARGET",
                "DT_ROW_REMOVE ids must be an integer array",
                span,
            ));
        }
        let count = usize::try_from(count)
            .unwrap_or(usize::MAX)
            .min(target.length);
        let ids = self
            .read_array_range(&target, 0, count)
            .into_iter()
            .map(|value| value.as_int())
            .collect::<Vec<_>>();
        if !self.data_table_row_captures.is_empty() {
            let selected = ids.iter().copied().collect::<HashSet<_>>();
            self.detach_data_table_rows(name, generation, Some(&selected), span)?;
        }
        let removed = self
            .data_table_for_generation_mut(name, generation)
            .expect("table existence checked")
            .remove_rows(&ids);
        Ok(removed as i64)
    }

    fn suspend_data_table_row_add(
        &mut self,
        table: EraString,
        values: Vec<(EraString, Option<DataValue>)>,
        generation: Option<u64>,
        span: Span,
    ) -> VmEvent {
        match self.suspend_host_with(
            HostRequest::TimePoint,
            HostContinuation::ExpressionDataTableRowAdd {
                table,
                values,
                generation,
            },
            span,
        ) {
            Ok(event) => event,
            Err(fault) => VmEvent::Fault { fault },
        }
    }

    pub(super) fn suspend_data_table_row_id(&mut self, span: Span) -> VmEvent {
        match self.suspend_host_with(
            HostRequest::TimePoint,
            HostContinuation::ExpressionDataTableRowId,
            span,
        ) {
            Ok(event) => event,
            Err(fault) => VmEvent::Fault { fault },
        }
    }

    pub(super) fn finish_data_table_row_add(
        &mut self,
        table: EraString,
        values: &[(EraString, Option<DataValue>)],
        generation: Option<u64>,
        id: i64,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let allocation_limit = self.data_table_allocation_limit(&table, generation);
        let key = generation.or_else(|| self.data.data_table_generations.get(&table).copied());
        let mut allocation_bytes = self.take_data_table_allocation(&table, key);
        let mut index = self.take_data_table_index(&table, generation);
        let result = self
            .data_table_for_generation_mut(&table, generation)
            .expect("DataTable exists while its row add is suspended")
            .add_validated_row_at_with_index(
                id,
                values,
                allocation_limit,
                &mut allocation_bytes,
                &mut index,
            );
        self.retain_data_table_index(table.clone(), generation, index);
        if let Some(bytes) = allocation_bytes {
            self.retain_data_table_allocation(table, key, bytes);
        }
        result.map_err(|error| self.data_table_fault("DT_ROW_ADD", error, span))
    }

    pub(super) fn finish_data_table_row_write(
        &mut self,
        input: DataTableRowWriteInput,
        span: Span,
    ) -> Result<DataTableRowWriteResult, VmEvent> {
        if self
            .data_table_for_generation(&input.name, input.generation)
            .is_none()
        {
            return Ok(DataTableRowWriteResult::Value(-1));
        }
        let columns = self.resolve_mutable_array_slice_values(
            input.columns,
            Vec::new(),
            "DataTable row columns",
            span,
        )?;
        let values = self.resolve_mutable_array_slice_values(
            input.values,
            Vec::new(),
            "DataTable row values",
            span,
        )?;
        let column_type = self
            .resolved_layout(columns.variable)
            .map(|layout| layout.value_type);
        let value_type = self
            .resolved_layout(values.variable)
            .map(|layout| layout.value_type);
        if column_type != Some(ValueType::String)
            || !matches!(value_type, Some(ValueType::Integer | ValueType::String))
        {
            return Err(self.fault(
                "E_DT_ROW_WRITE_TARGET",
                "DataTable row array overload requires string column names and integer or string values",
                span,
            ));
        }
        let count = input
            .count
            .min(columns.length as i64)
            .min(values.length as i64);
        if input.set && count <= 0 {
            if let Some(token) = input.row_capture {
                self.release_data_table_row_capture(token);
            }
            return Ok(DataTableRowWriteResult::Value(count));
        }
        let pairs = if count <= 0 {
            Vec::new()
        } else {
            self.read_array_range(&columns, 0, count as usize)
                .into_iter()
                .zip(self.read_array_range(&values, 0, count as usize))
                .map(|(column, value)| {
                    let value = match value_type {
                        Some(ValueType::String) => DataValue::String(value.as_era_string()),
                        Some(ValueType::Integer) => DataValue::Int(value.as_int()),
                        None => unreachable!("value type checked"),
                    };
                    (column.as_era_string(), value)
                })
                .collect::<Vec<_>>()
        };
        if !input.set {
            self.record_data_table_row_write_icu(
                "DT_ROW_ADD",
                &input.name,
                pairs.iter().map(|(name, _)| name.clone()),
                span,
            );
            let pairs = pairs
                .into_iter()
                .map(|(name, value)| (name, Some(value)))
                .collect::<Vec<_>>();
            let id = self.finish_data_table_row_add(
                input.name,
                &pairs,
                input.generation,
                input.reserved_id.expect("row id reserved before arguments"),
                span,
            )?;
            return Ok(DataTableRowWriteResult::Value(id));
        }
        self.record_data_table_row_write_icu(
            "DT_ROW_SET",
            &input.name,
            pairs.iter().map(|(name, _)| name.clone()),
            span,
        );
        if let Some(token) = input.row_capture {
            let result = pairs.iter().try_for_each(|(column, value)| {
                self.validate_data_table_row_column(
                    &input.name,
                    input.generation,
                    column,
                    value_type,
                    "DT_ROW_SET",
                    span,
                )?;
                self.set_captured_data_table_cell(token, column, Some(value))
                    .map_err(|error| self.data_table_fault("DT_ROW_SET", error, span))
            });
            self.release_data_table_row_capture(token);
            return result.map(|_| DataTableRowWriteResult::Value(count));
        }
        let allocation_limit = self.data_table_allocation_limit(&input.name, input.generation);
        let table = self
            .data_table_for_generation_mut(&input.name, input.generation)
            .expect("table existence checked");
        let result = pairs
            .iter()
            .try_for_each(|pair| {
                table
                    .set_row_era_with_limit(
                        input.id.expect("set row id checked"),
                        std::slice::from_ref(pair),
                        allocation_limit,
                    )
                    .map(|_| ())
            })
            .map(|_| count);
        result.map(DataTableRowWriteResult::Value).map_err(|error| {
            self.data_table_fault(
                if input.set {
                    "DT_ROW_SET"
                } else {
                    "DT_ROW_ADD"
                },
                error,
                span,
            )
        })
    }

    pub(super) fn continue_data_table_row_pairs(
        &mut self,
        machine: &mut ExpressionMachine,
        state: DataTableRowPairsState,
        span: Span,
    ) -> Result<Option<VmEvent>, VmEvent> {
        if state.next < state.pairs.len() {
            let column = state.pairs[state.next].0.clone();
            machine.push(column, ExpressionSink::DataTableRowPairName { state });
            return Ok(None);
        }
        if !state.set {
            self.record_data_table_row_write_icu(
                "DT_ROW_ADD",
                &state.name,
                state.values.iter().map(|(name, _)| name.clone()),
                span,
            );
            let id = self.finish_data_table_row_add(
                state.name,
                &state.values,
                state.generation,
                state.id.expect("row id reserved before arguments"),
                span,
            )?;
            machine
                .push_value(Value::Int(id))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
            return Ok(None);
        }
        self.record_data_table_row_write_icu(
            "DT_ROW_SET",
            &state.name,
            state.values.iter().map(|(name, _)| name.clone()),
            span,
        );
        if let Some(token) = state.row_capture {
            self.release_data_table_row_capture(token);
        }
        machine
            .push_value(Value::Int(state.next as i64))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        Ok(None)
    }

    pub(super) fn push_data_table_row_pair(
        &mut self,
        state: &mut DataTableRowPairsState,
        column: EraString,
        value: Option<DataValue>,
        span: Span,
    ) -> Result<(), VmEvent> {
        let pair = (column, value);
        if state.set {
            let result = if let Some(token) = state.row_capture {
                self.set_captured_data_table_cell(token, &pair.0, pair.1.as_ref())
            } else {
                let allocation_limit =
                    self.data_table_allocation_limit(&state.name, state.generation);
                self.data_table_for_generation_mut(&state.name, state.generation)
                    .expect("table existence checked")
                    .set_row_nullable_era_with_limit(
                        state.id.expect("set row id checked"),
                        std::slice::from_ref(&pair),
                        allocation_limit,
                    )
                    .map(|_| ())
            };
            result.map_err(|error| self.data_table_fault("DT_ROW_SET", error, span))?;
        }
        state.values.push(pair);
        state.next += 1;
        Ok(())
    }

    fn record_data_table_row_write_icu(
        &mut self,
        builtin: &str,
        table_name: &EraString,
        mut columns: impl Iterator<Item = EraString>,
        span: Span,
    ) {
        let uses_icu = self.data.data_tables.get(table_name).is_some_and(|table| {
            table.has_string_unique_constraint()
                || columns.any(|name| {
                    name.as_str()
                        .is_some_and(|name| table.column_lookup_uses_collation(name))
                })
        });
        if uses_icu {
            self.record_approximation(builtin, "icu-root-collation", span);
        }
    }

    pub(super) fn finish_data_table_select_with_generation(
        &mut self,
        name: &EraString,
        filter: Option<&str>,
        sort: Option<&str>,
        output: Option<(VariableId, Vec<i64>)>,
        generation: Option<u64>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        self.record_approximation("DT_SELECT", "datatable-expression-subset", span);
        let uses_collation = self
            .data_table_for_generation(name, generation)
            .is_some_and(|table| {
                (filter.is_some() || sort.is_some())
                    && table
                        .columns
                        .iter()
                        .any(|column| column.kind == DataKind::String)
            });
        if uses_collation {
            self.record_approximation("DT_SELECT", "icu-root-collation", span);
        }
        if self.data_table_for_generation(name, generation).is_none() {
            return Ok(-1);
        }
        let detached = generation.is_some_and(|generation| {
            self.data.data_table_generations.get(name).copied() != Some(generation)
        });
        let key = (
            name.clone(),
            filter.unwrap_or_default().to_owned(),
            sort.unwrap_or_default().to_owned(),
        );
        let plan = match (!detached)
            .then(|| self.data_table_query_cache.get(&key))
            .flatten()
        {
            Some(plan) => plan.clone(),
            None => {
                let plan = self
                    .data_table_for_generation(name, generation)
                    .expect("table existence checked")
                    .compile_query(filter, sort)
                    .map_err(|error| match error {
                        DataTableQueryError::Filter(message) => {
                            self.fault("E_DT_FILTER", &message, span)
                        }
                        DataTableQueryError::Sort(message) => {
                            self.fault("E_DT_SORT", &message, span)
                        }
                    })?;
                let entry_bytes = data_table_query_cache_entry_bytes(&key, &plan);
                if !detached && entry_bytes <= MAX_DATA_TABLE_QUERY_CACHE_BYTES {
                    let cache_bytes = self
                        .data_table_query_cache
                        .iter()
                        .map(|(key, plan)| data_table_query_cache_entry_bytes(key, plan))
                        .fold(0_usize, usize::saturating_add);
                    if self.data_table_query_cache.len() >= MAX_DATA_TABLE_QUERY_CACHE_ENTRIES
                        || cache_bytes.saturating_add(entry_bytes)
                            > MAX_DATA_TABLE_QUERY_CACHE_BYTES
                    {
                        self.data_table_query_cache.clear();
                    }
                    self.data_table_query_cache.insert(key, plan.clone());
                }
                plan
            }
        };
        let allocation_limit = self.data_table_allocation_limit(name, generation);
        let candidate = if let Some((column, value)) = plan.point_key() {
            let mut index = self.take_data_table_index(name, generation);
            let rows = self
                .data_table_for_generation(name, generation)
                .and_then(|table| {
                    if let (0, DataValue::Int(id)) = (column, &value) {
                        Some(index.row_index(table, *id).into_iter().collect())
                    } else {
                        index.point_rows(table, column, &value)
                    }
                });
            self.retain_data_table_index(name.clone(), generation, index);
            rows
        } else {
            None
        };
        let (ids, history_changed) = {
            let table = self
                .data_table_for_generation(name, generation)
                .expect("table existence checked");
            let previous = table.select_index_count();
            let ids = table.select_ids_with_plan_and_candidate(
                &plan,
                allocation_limit,
                candidate.as_deref(),
            );
            (ids, previous != table.select_index_count())
        };
        if history_changed {
            let key = generation.or_else(|| self.data.data_table_generations.get(name).copied());
            self.invalidate_data_table_allocation(name, key);
            self.data_table_sibling_cache = None;
        }
        let ids = ids.map_err(|error| match error {
            DataTableQueryError::Filter(message) => self.fault("E_DT_FILTER", &message, span),
            DataTableQueryError::Sort(message) => self.fault("E_DT_SORT", &message, span),
        })?;
        let implicit = output.is_none();
        let (variable, prefix) = output.unwrap_or_else(|| {
            (
                self.resolve_variable("RESULT").unwrap_or(VariableId::MAX),
                Vec::new(),
            )
        });
        if variable == VariableId::MAX {
            return Err(self.fault(
                "E_DT_SELECT_TARGET",
                "RESULT output storage is unavailable",
                span,
            ));
        }
        let target =
            self.resolve_mutable_array_slice_values(variable, prefix, "DT_SELECT", span)?;
        let Some(layout) = self.resolved_layout(target.variable) else {
            return Err(self.fault(
                "E_DT_SELECT_TARGET",
                "DT_SELECT output has an invalid variable layout",
                span,
            ));
        };
        if layout.value_type != ValueType::Integer {
            return Err(self.fault(
                "E_DT_SELECT_TARGET",
                "DT_SELECT output must be an integer array",
                span,
            ));
        }
        let offset = usize::from(implicit);
        for (index, id) in ids
            .iter()
            .take(target.length.saturating_sub(offset))
            .enumerate()
        {
            let mut indices = target.prefix.clone();
            indices.push((index + offset) as i64);
            self.set_internal(target.variable, indices, Value::Int(*id));
        }
        if implicit && target.length != 0 {
            let mut indices = target.prefix;
            indices.push(0);
            self.set_internal(target.variable, indices, Value::Int(ids.len() as i64));
        }
        Ok(ids.len() as i64)
    }

    pub(super) fn finish_data_table_to_xml_with_generation(
        &mut self,
        name: &EraString,
        schema_output: Option<brera_core::VariableTarget>,
        _indices: Vec<i64>,
        generation: Option<u64>,
        span: Span,
    ) -> Result<String, VmEvent> {
        self.record_approximation("DT_TOXML", "canonical-datatable-xml", span);
        let Some(table) = self.data_table_for_generation(name, generation) else {
            return Ok(String::new());
        };
        let Some(name) = name.as_str() else {
            return Err(self.fault(
                "E_DT_XML_VALUE",
                "DT_TOXML cannot serialize an invalid UTF-16 DataTable name",
                span,
            ));
        };
        let (schema, data) = crate::data_table_xml::to_xml_with_limit(
            name,
            table,
            Some(super::MAX_STRING_RESULT_BYTES),
        )
        .map_err(|error| self.fault("E_DT_XML_VALUE", &error.to_string(), span))?;
        let implicit = schema_output.is_none();
        let (variable, target_indices) = if let Some(target) = schema_output {
            let variable = self.resolve_reference_checked(target.variable, span)?;
            let Some(layout) = self.resolved_layout(variable) else {
                return Err(self.fault(
                    "E_DT_XML_TARGET",
                    "DT_TOXML schema output has an invalid variable layout",
                    span,
                ));
            };
            if layout.value_type != ValueType::String
                || layout.dimensions.len() != 1
                || layout.character
                || layout.constant
            {
                return Err(self.fault(
                    "E_DT_XML_TARGET",
                    "DT_TOXML schema output must be a mutable one-dimensional string array",
                    span,
                ));
            }
            (variable, vec![0])
        } else {
            let variable = self.resolve_variable("RESULTS").ok_or_else(|| {
                self.fault(
                    "E_DT_XML_TARGET",
                    "DT_TOXML schema output storage is unavailable",
                    span,
                )
            })?;
            let target =
                self.resolve_mutable_array_slice_values(variable, Vec::new(), "DT_TOXML", span)?;
            (target.variable, vec![usize::from(implicit) as i64])
        };
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault(
                "E_DT_XML_TARGET",
                "DT_TOXML schema output has an invalid variable layout",
                span,
            ));
        };
        if layout.value_type != ValueType::String {
            return Err(self.fault(
                "E_DT_XML_TARGET",
                "DT_TOXML schema output must be a string array",
                span,
            ));
        }
        if target_indices.len() != 1
            || target_indices[0] < 0
            || target_indices[0] >= i64::from(layout.dimensions[0])
        {
            return Err(self.fault(
                "E_DT_XML_TARGET",
                "DT_TOXML schema output array is too small",
                span,
            ));
        }
        self.set_checked(variable, target_indices, Value::String(schema), span)?;
        Ok(data)
    }
}
