use brera_core::EraString;
use icu_collator::{
    Collator, CollatorBorrowed, CollatorPreferences,
    options::{CollatorOptions, Strength},
};
use indexmap::IndexMap;
use jiff::{
    Timestamp, civil,
    tz::{AmbiguousOffset, Dst, TimeZone},
};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, hash_map::RandomState},
    fmt::Write,
    hash::BuildHasher,
    mem::size_of,
    sync::OnceLock,
};

pub type DataTables = IndexMap<EraString, DataTable>;

pub(crate) fn data_table_timezone(value: &str) -> Result<TimeZone, jiff::Error> {
    if let Some(rule) = value.strip_prefix("POSIX:") {
        TimeZone::posix(rule)
    } else {
        TimeZone::get(value)
    }
}

pub(crate) fn format_single(value: f32) -> String {
    if value.is_finite() {
        format_float_general(ryu::Buffer::new().format_finite(value), 9)
    } else if value.is_nan() {
        "NaN".into()
    } else if value.is_sign_negative() {
        "-Infinity".into()
    } else {
        "Infinity".into()
    }
}

pub(crate) fn format_double(value: f64) -> String {
    if value.is_finite() {
        format_float_general(ryu::Buffer::new().format_finite(value), 17)
    } else if value.is_nan() {
        "NaN".into()
    } else if value.is_sign_negative() {
        "-Infinity".into()
    } else {
        "Infinity".into()
    }
}

fn format_float_general(raw: &str, threshold: i32) -> String {
    let (sign, raw) = raw.strip_prefix('-').map_or(("", raw), |raw| ("-", raw));
    let (mantissa, explicit_exponent) =
        raw.split_once(['e', 'E'])
            .map_or((raw, 0), |(mantissa, exponent)| {
                (
                    mantissa,
                    exponent.parse::<i32>().expect("Ryu exponent is numeric"),
                )
            });
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{fraction}");
    let Some(first) = digits.bytes().position(|digit| digit != b'0') else {
        return format!("{sign}0");
    };
    let exponent = explicit_exponent + whole.len() as i32 - first as i32 - 1;
    let digits = digits[first..].trim_end_matches('0');
    if exponent < -4 || exponent >= threshold {
        let mut result = format!("{sign}{}", &digits[..1]);
        if digits.len() > 1 {
            result.push('.');
            result.push_str(&digits[1..]);
        }
        let exp_sign = if exponent < 0 { '-' } else { '+' };
        result.push_str(&format!("E{exp_sign}{:02}", exponent.unsigned_abs()));
        return result;
    }
    let point = exponent + 1;
    let mut result = String::from(sign);
    if point <= 0 {
        result.push_str("0.");
        result.extend(std::iter::repeat_n('0', (-point) as usize));
        result.push_str(digits);
    } else if point as usize >= digits.len() {
        result.push_str(digits);
        result.extend(std::iter::repeat_n('0', point as usize - digits.len()));
    } else {
        result.push_str(&digits[..point as usize]);
        result.push('.');
        result.push_str(&digits[point as usize..]);
    }
    result
}

fn is_false(value: &bool) -> bool {
    !value
}

pub(crate) const MAX_DATA_TABLE_ROWS: usize = 1_000_000;
pub(crate) const MAX_DATA_TABLE_CELLS: usize = 10_000_000;
pub(crate) const MAX_DATA_TABLE_COLUMNS: usize = 65_536;
pub(crate) const MAX_DATA_TABLE_CONSTRAINTS: usize = 4_096;
pub(crate) const MAX_DATA_TABLE_CONSTRAINT_FIELDS: usize = 65_536;
pub(crate) const MAX_DATA_TABLE_CONSTRAINT_WORK: usize = 10_000_000;
pub(crate) const MAX_DATA_TABLE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_SELECT_INDEXES: usize = 1_024;
const ALLOCATION_OVERHEAD: usize = 16;
pub(crate) const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;
const MAX_POINT_INDEXES: usize = 4;

#[derive(Debug, Default)]
pub(crate) struct DataTableIndexCache {
    ids: Option<HashMap<i64, usize>>,
    ids_disabled: bool,
    point: Vec<(usize, HashMap<UniqueValue, Vec<usize>>, usize)>,
    point_bytes: usize,
    point_disabled: Vec<usize>,
    point_candidate: Option<usize>,
    unique: Option<Vec<UniqueIndex>>,
    unique_bytes: usize,
    unique_disabled: bool,
}

impl DataTableIndexCache {
    pub(crate) fn row_index(&mut self, table: &DataTable, id: i64) -> Option<usize> {
        if self.ids.is_none() && !self.ids_disabled {
            if table.rows.len() > MAX_INDEX_BYTES.saturating_sub(self.point_bytes) / 40 {
                self.ids_disabled = true;
            } else {
                let mut ids = HashMap::with_capacity(table.rows.len());
                for (index, row) in table.rows.iter().enumerate() {
                    let Some(Some(DataValue::Int(row_id))) = row.values.first() else {
                        self.ids_disabled = true;
                        return table.row_index(id);
                    };
                    if ids.insert(*row_id, index).is_some() {
                        self.ids_disabled = true;
                        return table.row_index(id);
                    }
                }
                self.ids = Some(ids);
            }
        }
        self.ids
            .as_ref()
            .map_or_else(|| table.row_index(id), |ids| ids.get(&id).copied())
    }

    pub(crate) fn invalidate_unique(&mut self) {
        self.unique = None;
        self.unique_bytes = 0;
        self.unique_disabled = false;
        self.invalidate_point();
    }

    fn invalidate_point(&mut self) {
        self.point.clear();
        self.point_bytes = 0;
        self.point_disabled.clear();
        self.point_candidate = None;
    }

    fn invalidate_point_column(&mut self, column: usize) {
        if let Some(position) = self
            .point
            .iter()
            .position(|(cached, _, _)| *cached == column)
        {
            self.point_bytes -= self.point.remove(position).2;
        }
        self.point_disabled.retain(|cached| *cached != column);
        if self.point_candidate == Some(column) {
            self.point_candidate = None;
        }
    }

    fn validate_update(
        &mut self,
        table: &DataTable,
        row: usize,
        column: usize,
        updated: &DataRow,
    ) -> Result<(), DataTableError> {
        if table.constraints.iter().skip(1).any(|constraint| {
            constraint.columns.contains(&column)
                && !data_values_equal(
                    table.rows[row].values[column].as_ref(),
                    updated.values[column].as_ref(),
                    table.case_sensitive,
                )
        }) {
            self.prepare_unique(table);
        }
        let Some(indexes) = &self.unique else {
            return table.validate_row_unique(updated, Some(row), false);
        };
        if !table.within_constraint_budget(table.rows.len()) {
            return Err(DataTableError::Budget);
        }
        if data_values_equal(
            table.rows[row].values[column].as_ref(),
            updated.values[column].as_ref(),
            table.case_sensitive,
        ) {
            return Ok(());
        }
        for (index, constraint) in indexes.iter().zip(table.constraints.iter().skip(1)) {
            if !constraint.columns.contains(&column) {
                continue;
            }
            let Some(hash) = index.hash(updated, constraint, table.case_sensitive) else {
                return table.validate_row_unique(updated, Some(row), false);
            };
            if index.contains_except(table, updated, constraint, hash, Some(row)) {
                return Err(DataTableError::DuplicateValue);
            }
        }
        Ok(())
    }

    fn record_update(&mut self, table: &DataTable, row: usize, column: usize, previous: &DataRow) {
        self.invalidate_point_column(column);
        let Some(indexes) = &mut self.unique else {
            return;
        };
        if data_values_equal(
            previous.values[column].as_ref(),
            table.rows[row].values[column].as_ref(),
            table.case_sensitive,
        ) {
            return;
        }
        for (index, constraint) in indexes.iter_mut().zip(table.constraints.iter().skip(1)) {
            if !constraint.columns.contains(&column) {
                continue;
            }
            let Some(old_hash) = index.hash(previous, constraint, table.case_sensitive) else {
                self.invalidate_unique();
                return;
            };
            let Some(new_hash) = index.hash(&table.rows[row], constraint, table.case_sensitive)
            else {
                self.invalidate_unique();
                return;
            };
            if !index.remove(table, constraint, row, old_hash)
                || !index.insert(table, constraint, row, new_hash, &mut self.unique_bytes)
            {
                self.invalidate_unique();
                return;
            }
        }
    }

    pub(crate) fn point_rows(
        &mut self,
        table: &DataTable,
        column: usize,
        value: &DataValue,
    ) -> Option<Vec<usize>> {
        if !table.columns.get(column).is_some_and(|column| {
            matches!(
                (column.kind, value),
                (
                    DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64,
                    DataValue::Int(_)
                ) | (DataKind::String, DataValue::String(_))
            )
        }) {
            self.point_candidate = None;
            return None;
        }
        if let Some(position) = self
            .point
            .iter()
            .position(|(cached, _, _)| *cached == column)
        {
            self.point_candidate = None;
            let entry = self.point.remove(position);
            let result = entry
                .1
                .get(&unique_value(Some(value), table.case_sensitive))
                .cloned()
                .unwrap_or_default();
            self.point.push(entry);
            return Some(result);
        }
        if self.point_disabled.contains(&column) || self.point_disabled.len() == MAX_POINT_INDEXES {
            self.point_candidate = None;
            return None;
        }
        if self.point.len() == MAX_POINT_INDEXES {
            if self.point_candidate != Some(column) {
                self.point_candidate = Some(column);
                return None;
            }
            self.point_bytes -= self.point.remove(0).2;
        }
        self.point_candidate = None;
        let id_bytes = self
            .ids
            .as_ref()
            .map_or(0, |ids| ids.len().saturating_mul(40))
            .saturating_add(self.point_bytes);
        if table.rows.len() > MAX_INDEX_BYTES.saturating_sub(id_bytes) / 96 {
            self.point_disabled.push(column);
            return None;
        }
        let mut rows = HashMap::<UniqueValue, Vec<usize>>::new();
        let mut key_bytes = 0_usize;
        let mut row_bytes = 0_usize;
        for (index, row) in table.rows.iter().enumerate() {
            match row.values.get(column) {
                Some(Some(row_value))
                    if std::mem::discriminant(row_value) == std::mem::discriminant(value) =>
                {
                    if matches!(row_value, DataValue::String(value) if value.as_str().is_none()) {
                        self.point_disabled.push(column);
                        return None;
                    }
                    let key = unique_value(Some(row_value), table.case_sensitive);
                    if !rows.contains_key(&key) {
                        key_bytes = key_bytes.saturating_add(match &key {
                            UniqueValue::String(key, signature) => key.capacity().saturating_add(
                                signature.capacity().saturating_mul(std::mem::size_of::<(
                                    usize,
                                    u16,
                                )>(
                                )),
                            ),
                            UniqueValue::RawString(units) => {
                                units.capacity().saturating_mul(std::mem::size_of::<u16>())
                            }
                            _ => 0,
                        });
                        if key_bytes > MAX_INDEX_BYTES.saturating_sub(id_bytes) {
                            self.point_disabled.push(column);
                            return None;
                        }
                    }
                    let matching = rows.entry(key).or_default();
                    let previous = matching.capacity();
                    matching.push(index);
                    row_bytes = row_bytes.saturating_add(
                        matching
                            .capacity()
                            .saturating_sub(previous)
                            .saturating_mul(std::mem::size_of::<usize>()),
                    );
                    if rows
                        .capacity()
                        .saturating_mul(80)
                        .saturating_add(key_bytes)
                        .saturating_add(row_bytes)
                        > MAX_INDEX_BYTES.saturating_sub(id_bytes)
                    {
                        self.point_disabled.push(column);
                        return None;
                    }
                }
                Some(None) => {}
                _ => {
                    self.point_disabled.push(column);
                    return None;
                }
            }
        }
        let point_bytes = rows
            .capacity()
            .saturating_mul(80)
            .saturating_add(key_bytes)
            .saturating_add(row_bytes);
        if point_bytes > MAX_INDEX_BYTES.saturating_sub(id_bytes) {
            self.point_disabled.push(column);
            return None;
        }
        let result = rows
            .get(&unique_value(Some(value), table.case_sensitive))
            .cloned()
            .unwrap_or_default();
        self.point_bytes += point_bytes;
        self.point.push((column, rows, point_bytes));
        Some(result)
    }

    fn prepare_unique(&mut self, table: &DataTable) {
        if self.unique.is_some() || self.unique_disabled || table.constraints.len() <= 1 {
            return;
        }
        let mut indexes = (1..table.constraints.len())
            .map(|_| UniqueIndex::default())
            .collect::<Vec<_>>();
        let Some(mut bytes) = indexes
            .len()
            .checked_mul(size_of::<UniqueIndex>())
            .and_then(|bytes| bytes.checked_add(ALLOCATION_OVERHEAD))
            .filter(|bytes| *bytes <= MAX_INDEX_BYTES)
        else {
            self.unique_disabled = true;
            return;
        };
        for (row_number, row) in table.rows.iter().enumerate() {
            for (index, constraint) in indexes.iter_mut().zip(table.constraints.iter().skip(1)) {
                let Some(hash) = index.hash(row, constraint, table.case_sensitive) else {
                    self.unique_disabled = true;
                    return;
                };
                if index.contains(table, row, constraint, hash)
                    || !index.insert(table, constraint, row_number, hash, &mut bytes)
                {
                    self.unique_disabled = true;
                    return;
                }
            }
        }
        self.unique_bytes = bytes;
        self.unique = Some(indexes);
    }

    fn validate_append(&self, table: &DataTable, row: &DataRow) -> Result<(), DataTableError> {
        let Some(indexes) = &self.unique else {
            return table.validate_row_unique(row, None, true);
        };
        if !table.within_constraint_budget(table.rows.len()) {
            return Err(DataTableError::Budget);
        }
        for (index, constraint) in indexes.iter().zip(table.constraints.iter().skip(1)) {
            let Some(hash) = index.hash(row, constraint, table.case_sensitive) else {
                return table.validate_row_unique(row, None, true);
            };
            if index.contains(table, row, constraint, hash) {
                return Err(DataTableError::DuplicateValue);
            }
        }
        Ok(())
    }

    fn record_append(&mut self, table: &DataTable) {
        self.invalidate_point();
        let Some(row) = table.rows.last() else { return };
        if let Some(ids) = &mut self.ids
            && let Some(Some(DataValue::Int(id))) = row.values.first()
        {
            if table.rows.len() > MAX_INDEX_BYTES / 40 {
                self.ids = None;
                self.ids_disabled = true;
            } else {
                ids.insert(*id, table.rows.len() - 1);
            }
        }
        if let Some(indexes) = &mut self.unique {
            for (index, constraint) in indexes.iter_mut().zip(table.constraints.iter().skip(1)) {
                let Some(hash) = index.hash(row, constraint, table.case_sensitive) else {
                    self.unique = None;
                    self.unique_bytes = 0;
                    self.unique_disabled = true;
                    return;
                };
                if !index.insert(
                    table,
                    constraint,
                    table.rows.len() - 1,
                    hash,
                    &mut self.unique_bytes,
                ) {
                    self.unique = None;
                    self.unique_bytes = 0;
                    self.unique_disabled = true;
                    return;
                }
            }
        }
    }

    pub(crate) fn estimated_bytes(&self) -> (usize, usize) {
        (
            self.ids
                .as_ref()
                .map_or(0, |ids| ids.len().saturating_mul(40))
                .saturating_add(self.point_bytes),
            self.unique_bytes,
        )
    }
}

#[derive(Debug, Default)]
struct UniqueIndex {
    slots: Vec<u32>,
    count: usize,
    hash_builder: RandomState,
}

impl UniqueIndex {
    fn hash(
        &self,
        row: &DataRow,
        constraint: &UniqueConstraint,
        case_sensitive: bool,
    ) -> Option<u64> {
        Some(
            self.hash_builder
                .hash_one(unique_key(row, constraint, case_sensitive)?),
        )
    }

    fn contains(
        &self,
        table: &DataTable,
        row: &DataRow,
        constraint: &UniqueConstraint,
        hash: u64,
    ) -> bool {
        self.contains_except(table, row, constraint, hash, None)
    }

    fn contains_except(
        &self,
        table: &DataTable,
        row: &DataRow,
        constraint: &UniqueConstraint,
        hash: u64,
        skip: Option<usize>,
    ) -> bool {
        if self.slots.is_empty() {
            return false;
        }
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        while self.slots[slot] != 0 {
            let row_number = self.slots[slot] as usize - 1;
            let existing = &table.rows[row_number];
            if Some(row_number) != skip
                && constraint.columns.iter().all(|&column| {
                    data_values_equal(
                        existing.values[column].as_ref(),
                        row.values[column].as_ref(),
                        table.case_sensitive,
                    )
                })
            {
                return true;
            }
            slot = (slot + 1) & mask;
        }
        false
    }

    fn remove(
        &mut self,
        table: &DataTable,
        constraint: &UniqueConstraint,
        row: usize,
        hash: u64,
    ) -> bool {
        if self.slots.is_empty() {
            return false;
        }
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        while self.slots[slot] != 0 && self.slots[slot] as usize - 1 != row {
            slot = (slot + 1) & mask;
        }
        if self.slots[slot] == 0 {
            return false;
        }
        self.slots[slot] = 0;
        self.count -= 1;
        slot = (slot + 1) & mask;
        while self.slots[slot] != 0 {
            let value = std::mem::replace(&mut self.slots[slot], 0);
            let Some(hash) = self.hash(
                &table.rows[value as usize - 1],
                constraint,
                table.case_sensitive,
            ) else {
                return false;
            };
            Self::insert_slot(&mut self.slots, value, hash);
            slot = (slot + 1) & mask;
        }
        true
    }

    fn insert(
        &mut self,
        table: &DataTable,
        constraint: &UniqueConstraint,
        row_number: usize,
        hash: u64,
        bytes: &mut usize,
    ) -> bool {
        if self.count.saturating_add(1).saturating_mul(4) > self.slots.len().saturating_mul(3) {
            let next = self.slots.len().saturating_mul(2).max(16);
            let Some(total) = next
                .checked_sub(self.slots.len())
                .and_then(|slots| slots.checked_mul(size_of::<u32>()))
                .and_then(|extra| bytes.checked_add(extra))
                .filter(|total| *total <= MAX_INDEX_BYTES)
            else {
                return false;
            };
            let mut slots = vec![0; next];
            for &value in &self.slots {
                if value != 0 {
                    let Some(old_hash) = self.hash(
                        &table.rows[value as usize - 1],
                        constraint,
                        table.case_sensitive,
                    ) else {
                        return false;
                    };
                    Self::insert_slot(&mut slots, value, old_hash);
                }
            }
            self.slots = slots;
            *bytes = total;
        }
        let Ok(value) = u32::try_from(row_number + 1) else {
            return false;
        };
        Self::insert_slot(&mut self.slots, value, hash);
        self.count += 1;
        true
    }

    fn insert_slot(slots: &mut [u32], value: u32, hash: u64) {
        let mask = slots.len() - 1;
        let mut slot = hash as usize & mask;
        while slots[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        slots[slot] = value;
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DataTable {
    pub case_sensitive: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) constraint_conflict: bool,
    pub timezone: String,
    pub columns: Vec<DataColumn>,
    pub constraints: Vec<UniqueConstraint>,
    pub(crate) select_indexes: RefCell<Vec<Vec<(u32, bool)>>>,
    pub rows: Vec<DataRow>,
    pub next_id: i64,
}

impl Default for DataTable {
    fn default() -> Self {
        Self {
            case_sensitive: true,
            constraint_conflict: false,
            timezone: "Etc/UTC".into(),
            columns: vec![DataColumn {
                name: EraString::from("id"),
                kind: DataKind::Int64,
                nullable: false,
                default: None,
                date_time_mode: DateTimeMode::UnspecifiedLocal,
            }],
            constraints: vec![UniqueConstraint {
                columns: vec![0],
                primary_key: true,
            }],
            select_indexes: RefCell::new(Vec::new()),
            rows: Vec::new(),
            next_id: 1,
        }
    }
}

impl DataTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_case_sensitive(&mut self, case_sensitive: bool) -> bool {
        if self.case_sensitive == case_sensitive {
            return true;
        }
        self.case_sensitive = case_sensitive;
        self.clear_select_indexes();
        self.constraint_conflict = self.unique_constraint_conflict().unwrap_or(true);
        !self.constraint_conflict
    }

    #[cfg(test)]
    pub(crate) fn has_constraint_conflict(&self) -> bool {
        self.constraint_conflict
    }

    pub(crate) fn restore_constraint_state(&mut self) -> Result<(), &'static str> {
        self.constraint_conflict = self.unique_constraint_conflict()?;
        self.validate_snapshot()
    }

    fn refresh_constraint_conflict(&mut self) {
        if self.constraint_conflict {
            self.constraint_conflict = self.unique_constraint_conflict().unwrap_or(true);
        }
    }

    pub(crate) fn validate_snapshot_budget(&self) -> Result<usize, &'static str> {
        if self.columns.len() > MAX_DATA_TABLE_COLUMNS
            || self.rows.len() > MAX_DATA_TABLE_ROWS
            || self
                .rows
                .len()
                .checked_mul(self.columns.len())
                .is_none_or(|cells| cells > MAX_DATA_TABLE_CELLS)
        {
            return Err("DataTable exceeds its row or cell budget");
        }
        let indexes = self.select_indexes.borrow();
        if indexes.len() > MAX_SELECT_INDEXES
            || indexes.iter().any(|index| {
                index.is_empty()
                    || index
                        .iter()
                        .any(|&(column, _)| column as usize >= self.columns.len())
            })
            || indexes
                .iter()
                .try_fold(0_usize, |count, index| count.checked_add(index.len()))
                .is_none_or(|count| count > MAX_DATA_TABLE_CONSTRAINT_FIELDS)
        {
            return Err("DataTable has invalid select indexes");
        }
        drop(indexes);
        let bytes = self
            .allocation_bytes()
            .filter(|bytes| *bytes <= MAX_DATA_TABLE_BYTES)
            .ok_or("DataTable exceeds its allocation budget")?;
        let fields = self
            .constraints
            .iter()
            .try_fold(0_usize, |count, constraint| {
                count.checked_add(constraint.columns.len())
            });
        if self.constraints.len() > MAX_DATA_TABLE_CONSTRAINTS
            || fields.is_none_or(|fields| {
                fields > MAX_DATA_TABLE_CONSTRAINT_FIELDS
                    || self
                        .rows
                        .len()
                        .checked_mul(fields)
                        .is_none_or(|work| work > MAX_DATA_TABLE_CONSTRAINT_WORK)
            })
        {
            return Err("DataTable exceeds its constraint budget");
        }
        Ok(bytes)
    }

    pub(crate) fn validate_snapshot(&self) -> Result<(), &'static str> {
        if self.timezone.is_empty() || self.timezone.len() > 128 {
            return Err("DataTable has an invalid timezone identifier");
        }
        if data_table_timezone(&self.timezone).is_err() {
            return Err("DataTable timezone identifier is unknown");
        }
        self.validate_snapshot_budget()?;
        if !self.within_constraint_budget(self.rows.len()) {
            return Err("DataTable exceeds its constraint budget");
        }
        let Some(id) = self.columns.first() else {
            return Err("DataTable has no id column");
        };
        if id.name != EraString::from("id") || id.kind != DataKind::Int64 || id.nullable {
            return Err("DataTable id column is not canonical");
        }
        if self.constraints.first()
            != Some(&UniqueConstraint {
                columns: vec![0],
                primary_key: true,
            })
            || self.constraints.iter().skip(1).any(|constraint| {
                constraint.primary_key
                    || constraint.columns.is_empty()
                    || constraint
                        .columns
                        .iter()
                        .any(|&column| column >= self.columns.len())
                    || constraint
                        .columns
                        .iter()
                        .enumerate()
                        .any(|(index, column)| constraint.columns[..index].contains(column))
            })
        {
            return Err("DataTable constraints are not canonical");
        }
        let mut column_names = self
            .columns
            .iter()
            .map(|column| &column.name)
            .collect::<Vec<_>>();
        column_names.sort_unstable_by(|left, right| left.cmp_utf16(right));
        if column_names
            .windows(2)
            .any(|pair| pair[0].cmp_utf16(pair[1]).is_eq())
        {
            return Err("DataTable column names are not distinct");
        }
        for (index, column) in self.columns.iter().enumerate() {
            if column
                .default
                .as_ref()
                .is_some_and(|value| column.kind.convert(value).as_ref() != Ok(value))
            {
                return Err("DataTable column default has an invalid type");
            }
            if column.kind != DataKind::DateTime
                && column.date_time_mode != DateTimeMode::UnspecifiedLocal
            {
                return Err("DataTable has a DateTimeMode on a non-DateTime column");
            }
            if column.kind == DataKind::DateTime
                && row_values_have_invalid_datetime_mode(
                    &self.rows,
                    index,
                    column.date_time_mode,
                    &self.timezone,
                )
            {
                return Err("DataTable DateTime value does not match its DateTimeMode");
            }
            if column.kind == DataKind::DateTime
                && column.default.as_ref().is_some_and(|value| {
                    !matches!(value, DataValue::DateTime(value) if valid_datetime_mode(*value, column.date_time_mode, &self.timezone))
                })
            {
                return Err("DataTable DateTime default does not match its DateTimeMode");
            }
        }
        for row in &self.rows {
            if row.values.len() != self.columns.len() {
                return Err("DataTable row has an invalid width");
            }
            if self.columns.iter().zip(&row.values).any(|(column, value)| {
                value.is_none() && !column.nullable
                    || value
                        .as_ref()
                        .is_some_and(|value| column.kind.convert(value).as_ref() != Ok(value))
            }) {
                return Err("DataTable row has an invalid value");
            }
            let Some(DataValue::Int(id)) = row.values.first().and_then(Option::as_ref) else {
                return Err("DataTable row has no integer id");
            };
            if *id >= self.next_id {
                return Err("DataTable next id is inconsistent");
            }
        }
        let conflict = self.unique_constraint_conflict()?;
        if conflict && !self.constraint_conflict {
            return Err("DataTable unique constraint has duplicate values");
        }
        if self.constraint_conflict && !conflict {
            return Err("DataTable constraint conflict marker is stale");
        }
        if self.next_id < 1 {
            return Err("DataTable next id is invalid");
        }
        Ok(())
    }

    fn unique_constraint_conflict(&self) -> Result<bool, &'static str> {
        for (constraint_index, constraint) in self.constraints.iter().enumerate() {
            if let [column] = constraint.columns.as_slice() {
                let mut values = HashSet::with_capacity(self.rows.len());
                for row in &self.rows {
                    if !values.insert(unique_value(
                        row.values[*column].as_ref(),
                        self.case_sensitive,
                    )) {
                        return if constraint_index == 0 {
                            Err("DataTable row ids are not unique")
                        } else {
                            Ok(true)
                        };
                    }
                }
            } else {
                let mut values = HashSet::with_capacity(self.rows.len());
                for row in &self.rows {
                    let key = constraint
                        .columns
                        .iter()
                        .map(|&column| {
                            unique_value(row.values[column].as_ref(), self.case_sensitive)
                        })
                        .collect::<Vec<_>>();
                    if !values.insert(key) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn allocation_bytes(&self) -> Option<usize> {
        estimate_allocation_bytes(&self.timezone, &self.columns, &self.constraints, &self.rows)
            .and_then(|bytes| bytes.checked_add(self.select_index_allocation_bytes()?))
    }

    pub(crate) fn select_index_count(&self) -> usize {
        self.select_indexes.borrow().len()
    }

    pub(crate) fn clear_select_indexes(&mut self) -> usize {
        let indexes = self.select_indexes.get_mut();
        let bytes = select_index_allocation_bytes(indexes).unwrap_or(usize::MAX);
        *indexes = Vec::new();
        bytes
    }

    pub(crate) fn retain_select_index(
        &self,
        index: Vec<(u32, bool)>,
        allocation_limit: usize,
    ) -> bool {
        let indexes = self.select_indexes.borrow();
        if indexes.iter().any(|existing| existing == &index) {
            return true;
        }
        let fields = indexes
            .iter()
            .try_fold(index.len(), |count, item| count.checked_add(item.len()));
        if index.is_empty()
            || indexes.len() >= MAX_SELECT_INDEXES
            || fields.is_none_or(|fields| fields > MAX_DATA_TABLE_CONSTRAINT_FIELDS)
        {
            return false;
        }
        let old_bytes = select_index_allocation_bytes(&indexes);
        let new_bytes = old_bytes.and_then(|bytes| {
            bytes
                .checked_add(size_of::<Vec<(u32, bool)>>())?
                .checked_add(if indexes.is_empty() {
                    ALLOCATION_OVERHEAD
                } else {
                    0
                })?
                .checked_add(vec_allocation_bytes::<(u32, bool)>(index.len())?)
        });
        let fits = self
            .allocation_bytes()
            .zip(old_bytes)
            .zip(new_bytes)
            .and_then(|((bytes, old), new)| bytes.checked_sub(old)?.checked_add(new))
            .is_some_and(|bytes| bytes <= allocation_limit.min(MAX_DATA_TABLE_BYTES));
        drop(indexes);
        if fits {
            self.select_indexes.borrow_mut().push(index);
        }
        fits
    }

    fn select_index_allocation_bytes(&self) -> Option<usize> {
        select_index_allocation_bytes(&self.select_indexes.borrow())
    }

    pub(crate) fn projected_allocation_bytes(
        timezone: &str,
        columns: &[DataColumn],
        constraints: &[UniqueConstraint],
        rows: &[DataRow],
        active_row: Option<&DataRow>,
        scratch_bytes: usize,
    ) -> Option<usize> {
        Self::projected_allocation_bytes_from_base(
            estimate_allocation_bytes(timezone, columns, constraints, rows)?,
            rows.len(),
            active_row,
            scratch_bytes,
        )
    }

    pub(crate) fn projected_allocation_bytes_from_base(
        bytes: usize,
        row_count: usize,
        active_row: Option<&DataRow>,
        scratch_bytes: usize,
    ) -> Option<usize> {
        Self::projected_allocation_bytes_with_row_bytes_from_base(
            bytes,
            row_count,
            match active_row {
                Some(row) => Some(row_allocation_bytes(row)?),
                None => None,
            },
            scratch_bytes,
        )
    }

    pub(crate) fn projected_allocation_bytes_with_row_bytes_from_base(
        mut bytes: usize,
        row_count: usize,
        active_row_bytes: Option<usize>,
        scratch_bytes: usize,
    ) -> Option<usize> {
        if let Some(row_bytes) = active_row_bytes {
            bytes = bytes
                .checked_add(row_bytes)?
                .checked_add(if row_count == 0 {
                    ALLOCATION_OVERHEAD
                } else {
                    0
                })?;
        }
        if scratch_bytes > 0 {
            bytes = bytes
                .checked_add(scratch_bytes)?
                .checked_add(ALLOCATION_OVERHEAD)?;
        }
        Some(bytes)
    }

    pub(crate) fn projected_default_row_allocation_bytes_from_base(
        current_bytes: usize,
        row_count: usize,
        columns: &[DataColumn],
    ) -> Option<usize> {
        let mut bytes = current_bytes
            .checked_add(row_layout_bytes(columns.len())?)?
            .checked_add(if row_count == 0 {
                ALLOCATION_OVERHEAD
            } else {
                0
            })?;
        for column in columns {
            bytes = bytes.checked_add(data_value_allocation_bytes(column.default.as_ref())?)?;
        }
        Some(bytes)
    }

    fn can_add_row_with_values<'a>(
        &self,
        values: impl Iterator<Item = Option<&'a DataValue>>,
        staging_bytes: usize,
        current_bytes: usize,
    ) -> bool {
        let Some(mut bytes) = row_layout_bytes(self.columns.len())
            .and_then(|layout| current_bytes.checked_add(layout))
            .and_then(|bytes| {
                bytes.checked_add(if self.rows.is_empty() {
                    ALLOCATION_OVERHEAD
                } else {
                    0
                })
            })
        else {
            return false;
        };
        for column in &self.columns {
            if let Some(DataValue::String(value)) = column.default.as_ref() {
                let Some(value_bytes) = era_string_allocation_bytes(value) else {
                    return false;
                };
                let Some(next) = bytes.checked_add(value_bytes) else {
                    return false;
                };
                bytes = next;
            }
        }
        for value in values {
            if let Some(DataValue::String(value)) = value {
                let Some(value_bytes) = era_string_allocation_bytes(value) else {
                    return false;
                };
                let Some(next) = bytes.checked_add(value_bytes) else {
                    return false;
                };
                bytes = next;
            }
        }
        let Some(bytes) = bytes.checked_add(staging_bytes) else {
            return false;
        };
        bytes <= MAX_DATA_TABLE_BYTES
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.column_index_era(&EraString::from(name))
    }

    pub fn column_index_era(&self, name: &EraString) -> Option<usize> {
        if let Some(index) = self.columns.iter().position(|column| column.name == *name) {
            return Some(index);
        }
        let mut matches = self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| {
                column_name_compare(&column.name, name, false) == std::cmp::Ordering::Equal
            })
            .map(|(index, _)| index);
        let index = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    pub(crate) fn column_lookup_uses_collation(&self, name: &str) -> bool {
        !self
            .columns
            .iter()
            .any(|column| column.name.as_str() == Some(name))
            && self.column_index(name).is_some()
    }

    pub(crate) fn has_string_unique_constraint(&self) -> bool {
        self.constraints.iter().any(|constraint| {
            constraint.columns.iter().any(|&index| {
                self.columns
                    .get(index)
                    .is_some_and(|column| column.kind == DataKind::String)
            })
        })
    }

    pub fn add_column(&mut self, name: String, kind: DataKind, nullable: bool) -> bool {
        self.add_column_era(EraString::from(name), kind, nullable)
    }

    pub fn add_column_era(&mut self, name: EraString, kind: DataKind, nullable: bool) -> bool {
        self.add_column_era_with_limit(name, kind, nullable, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn add_column_era_with_limit(
        &mut self,
        name: EraString,
        kind: DataKind,
        nullable: bool,
        allocation_limit: usize,
    ) -> bool {
        if name
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("id"))
            || self.column_index_era(&name).is_some()
            || !nullable && !self.rows.is_empty()
            || self.columns.len() >= MAX_DATA_TABLE_COLUMNS
            || self
                .rows
                .len()
                .checked_mul(self.columns.len().saturating_add(1))
                .is_none_or(|cells| cells > MAX_DATA_TABLE_CELLS)
            || self
                .allocation_bytes()
                .and_then(|bytes| {
                    bytes
                        .checked_add(size_of::<DataColumn>())?
                        .checked_add(era_string_allocation_bytes(&name)?)?
                        .checked_add(
                            self.rows
                                .len()
                                .checked_mul(size_of::<Option<DataValue>>())?,
                        )
                })
                .is_none_or(|bytes| bytes > allocation_limit)
        {
            return false;
        }
        self.columns.push(DataColumn {
            name,
            kind,
            nullable,
            default: None,
            date_time_mode: DateTimeMode::UnspecifiedLocal,
        });
        for row in &mut self.rows {
            row.values.push(None);
        }
        true
    }

    pub fn remove_column(&mut self, name: &str) -> bool {
        self.remove_column_era(&EraString::from(name))
    }

    pub fn remove_column_era(&mut self, name: &EraString) -> bool {
        let Some(index) = self.column_index_era(name) else {
            return false;
        };
        if self.columns[index]
            .name
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("id"))
        {
            return false;
        }
        self.columns.remove(index);
        self.constraints.retain_mut(|constraint| {
            if constraint.columns.contains(&index) {
                return false;
            }
            for column in &mut constraint.columns {
                if *column > index {
                    *column -= 1;
                }
            }
            true
        });
        for row in &mut self.rows {
            row.values.remove(index);
        }
        self.clear_select_indexes();
        self.refresh_constraint_conflict();
        true
    }

    pub fn set_column_default(
        &mut self,
        name: &str,
        value: &DataValue,
    ) -> Result<(), DataTableError> {
        self.set_column_default_era(&EraString::from(name), value)
    }

    pub fn set_column_default_era(
        &mut self,
        name: &EraString,
        value: &DataValue,
    ) -> Result<(), DataTableError> {
        self.set_column_default_era_with_limit(name, value, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn set_column_default_era_with_limit(
        &mut self,
        name: &EraString,
        value: &DataValue,
        allocation_limit: usize,
    ) -> Result<(), DataTableError> {
        let index = self
            .column_index_era(name)
            .ok_or(DataTableError::MissingColumn)?;
        if self.columns[index].kind == DataKind::String {
            let DataValue::String(input) = value else {
                return Err(DataTableError::Type);
            };
            let projected = self
                .allocation_bytes()
                .and_then(|bytes| bytes.checked_add(era_string_allocation_bytes(input)?));
            if projected.is_none_or(|bytes| bytes > allocation_limit) {
                return Err(DataTableError::Budget);
            }
        }
        let value = self.convert_column_value(index, value)?;
        let bytes = self
            .allocation_bytes()
            .and_then(|bytes| {
                bytes.checked_sub(data_value_allocation_bytes(
                    self.columns[index].default.as_ref(),
                )?)
            })
            .and_then(|bytes| bytes.checked_add(data_value_allocation_bytes(Some(&value))?))
            .ok_or(DataTableError::Budget)?;
        if bytes > allocation_limit {
            return Err(DataTableError::Budget);
        }
        self.columns[index].default = Some(value);
        Ok(())
    }

    pub fn add_row(&mut self, values: &[(String, DataValue)]) -> Result<i64, DataTableError> {
        let values = values
            .iter()
            .map(|(name, value)| (EraString::from(name.as_str()), value.clone()))
            .collect::<Vec<_>>();
        self.add_row_era(&values)
    }

    pub fn add_row_era(
        &mut self,
        values: &[(EraString, DataValue)],
    ) -> Result<i64, DataTableError> {
        self.add_row_era_with_limit(values, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn add_row_era_with_limit(
        &mut self,
        values: &[(EraString, DataValue)],
        allocation_limit: usize,
    ) -> Result<i64, DataTableError> {
        if values.len() > MAX_DATA_TABLE_COLUMNS
            || self.rows.len() >= MAX_DATA_TABLE_ROWS
            || self
                .rows
                .len()
                .checked_add(1)
                .and_then(|rows| rows.checked_mul(self.columns.len()))
                .is_none_or(|cells| cells > MAX_DATA_TABLE_CELLS)
            || !self.within_constraint_budget(self.rows.len().saturating_add(1))
        {
            return Err(DataTableError::Budget);
        }
        for (name, _) in values {
            self.writable_column_index_era(name)?;
        }
        let staging = Self::row_input_allocation_bytes(
            values.iter().map(|(name, value)| (name, Some(value))),
            values.len(),
        )
        .ok_or(DataTableError::Budget)?;
        let current_bytes = self.allocation_bytes().ok_or(DataTableError::Budget)?;
        if !self.can_add_row_with_values(
            values.iter().map(|(_, value)| Some(value)),
            staging,
            current_bytes,
        ) {
            return Err(DataTableError::Budget);
        }
        let values = values
            .iter()
            .cloned()
            .map(|(name, value)| (name, Some(value)))
            .collect::<Vec<_>>();
        self.add_row_nullable_at_with_bytes(
            self.next_id,
            &values,
            allocation_limit,
            Some(current_bytes),
            false,
            None,
        )
    }

    pub fn add_row_nullable(
        &mut self,
        values: &[(String, Option<DataValue>)],
    ) -> Result<i64, DataTableError> {
        let values = values
            .iter()
            .map(|(name, value)| (EraString::from(name.as_str()), value.clone()))
            .collect::<Vec<_>>();
        self.add_row_nullable_era(&values)
    }

    pub fn add_row_nullable_era(
        &mut self,
        values: &[(EraString, Option<DataValue>)],
    ) -> Result<i64, DataTableError> {
        self.add_row_nullable_era_with_limit(values, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn add_row_nullable_era_with_limit(
        &mut self,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
    ) -> Result<i64, DataTableError> {
        let id = self.next_id;
        self.add_row_nullable_at_era_with_limit(id, values, allocation_limit)
    }

    pub fn add_row_nullable_at(
        &mut self,
        id: i64,
        values: &[(String, Option<DataValue>)],
    ) -> Result<i64, DataTableError> {
        let values = values
            .iter()
            .map(|(name, value)| (EraString::from(name.as_str()), value.clone()))
            .collect::<Vec<_>>();
        self.add_row_nullable_at_era(id, &values)
    }

    pub fn add_row_nullable_at_era(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
    ) -> Result<i64, DataTableError> {
        self.add_row_nullable_at_era_with_limit(id, values, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn add_row_nullable_at_era_with_limit(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
    ) -> Result<i64, DataTableError> {
        self.add_row_nullable_at_with_bytes(id, values, allocation_limit, None, false, None)
    }

    pub(crate) fn add_validated_row_at_era_with_limit_cached(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
        allocation_bytes: &mut Option<usize>,
    ) -> Result<i64, DataTableError> {
        self.add_validated_row_at_with_index(
            id,
            values,
            allocation_limit,
            allocation_bytes,
            &mut DataTableIndexCache::default(),
        )
    }

    pub(crate) fn add_validated_row_at_with_index(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
        allocation_bytes: &mut Option<usize>,
        index: &mut DataTableIndexCache,
    ) -> Result<i64, DataTableError> {
        // VM-owned tables are validated on restore and remain valid through table operations.
        let known_unique = id >= self.next_id;
        let fixed_rows = known_unique
            && self.constraints.len() == 1
            && self.constraints[0].primary_key
            && self.constraints[0].columns == [0]
            && self
                .columns
                .iter()
                .all(|column| column.kind != DataKind::String);
        // The caller must discard this cache before any other mutable table access.
        let current_bytes = allocation_bytes.or_else(|| {
            fixed_rows
                .then(|| {
                    estimate_allocation_bytes(
                        &self.timezone,
                        &self.columns,
                        &self.constraints,
                        &[],
                    )?
                    .checked_add(vec_allocation_bytes::<DataRow>(self.rows.len())?)?
                    .checked_add(
                        vec_allocation_bytes::<Option<DataValue>>(self.columns.len())?
                            .checked_mul(self.rows.len())?,
                    )?
                    .checked_add(self.select_index_allocation_bytes()?)
                })
                .flatten()
                .or_else(|| self.allocation_bytes())
        });
        let select_bytes = self.select_index_allocation_bytes();
        index.prepare_unique(self);
        let result = self.add_row_nullable_at_with_bytes(
            id,
            values,
            allocation_limit,
            current_bytes,
            known_unique,
            Some(index),
        );
        if result.is_ok() {
            index.record_append(self);
            *allocation_bytes = current_bytes.zip(select_bytes).and_then(|(bytes, select)| {
                bytes
                    .checked_sub(select)?
                    .checked_add(row_allocation_bytes(self.rows.last()?)?)?
                    .checked_add(if self.rows.len() == 1 {
                        ALLOCATION_OVERHEAD
                    } else {
                        0
                    })
            });
        }
        result
    }

    fn add_row_nullable_at_with_bytes(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
        current_bytes: Option<usize>,
        known_unique: bool,
        index: Option<&DataTableIndexCache>,
    ) -> Result<i64, DataTableError> {
        if !known_unique && self.row_index(id).is_some() {
            return Err(DataTableError::DuplicateId);
        }
        if self.rows.len() >= MAX_DATA_TABLE_ROWS
            || self.columns.len() > MAX_DATA_TABLE_COLUMNS
            || self
                .rows
                .len()
                .checked_add(1)
                .and_then(|rows| rows.checked_mul(self.columns.len()))
                .is_none_or(|cells| cells > MAX_DATA_TABLE_CELLS)
        {
            return Err(DataTableError::Budget);
        }
        for (name, _) in values {
            self.writable_column_index_era(name)?;
        }
        let current_bytes = current_bytes
            .or_else(|| self.allocation_bytes())
            .ok_or(DataTableError::Budget)?;
        if !self.can_add_row_with_values(
            values.iter().map(|(_, value)| value.as_ref()),
            0,
            current_bytes,
        ) {
            return Err(DataTableError::Budget);
        }
        if !self.within_constraint_budget(self.rows.len() + 1) {
            return Err(DataTableError::Budget);
        }
        let mut row = DataRow {
            values: self
                .columns
                .iter()
                .map(|column| column.default.clone().map(DataValue::into_row_value))
                .collect(),
        };
        row.values[0] = Some(DataValue::Int(id));
        self.set_row_values(&mut row, values)?;
        if self
            .columns
            .iter()
            .zip(&row.values)
            .any(|(column, value)| !column.nullable && value.is_none())
        {
            return Err(DataTableError::Null);
        }
        if let Some(index) = index {
            index.validate_append(self, &row)?;
        } else {
            self.validate_row_unique(&row, None, true)?;
        }
        if row_allocation_bytes(&row)
            .and_then(|bytes| current_bytes.checked_add(bytes))
            .and_then(|bytes| {
                bytes.checked_add(if self.rows.is_empty() {
                    ALLOCATION_OVERHEAD
                } else {
                    0
                })
            })
            .is_none_or(|bytes| bytes > allocation_limit)
        {
            return Err(DataTableError::Budget);
        }
        self.next_id = self
            .next_id
            .max(id.checked_add(1).ok_or(DataTableError::IdOverflow)?);
        self.rows.push(row);
        self.clear_select_indexes();
        Ok(id)
    }

    pub fn set_row(
        &mut self,
        id: i64,
        values: &[(String, DataValue)],
    ) -> Result<usize, DataTableError> {
        let values = values
            .iter()
            .map(|(name, value)| (EraString::from(name.as_str()), value.clone()))
            .collect::<Vec<_>>();
        self.set_row_era(id, &values)
    }

    pub fn set_row_era(
        &mut self,
        id: i64,
        values: &[(EraString, DataValue)],
    ) -> Result<usize, DataTableError> {
        self.set_row_era_with_limit(id, values, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn set_row_era_with_limit(
        &mut self,
        id: i64,
        values: &[(EraString, DataValue)],
        allocation_limit: usize,
    ) -> Result<usize, DataTableError> {
        if values.len() > MAX_DATA_TABLE_COLUMNS {
            return Err(DataTableError::Budget);
        }
        let Some(row_index) = self.row_index(id) else {
            return Err(DataTableError::MissingRow);
        };
        let staged_values = Self::row_input_allocation_bytes(
            values.iter().map(|(name, value)| (name, Some(value))),
            values.len(),
        )
        .and_then(|bytes| {
            bytes.checked_add(row_values_allocation_bytes(
                values.iter().map(|(_, value)| Some(value)),
            )?)
        })
        .ok_or(DataTableError::Budget)?;
        if !self.can_stage_row(row_index, staged_values) {
            return Err(DataTableError::Budget);
        }
        let values = values
            .iter()
            .cloned()
            .map(|(name, value)| (name, Some(value)))
            .collect::<Vec<_>>();
        self.set_row_nullable_era_with_limit(id, &values, allocation_limit)
    }

    pub fn set_row_nullable(
        &mut self,
        id: i64,
        values: &[(String, Option<DataValue>)],
    ) -> Result<usize, DataTableError> {
        let values = values
            .iter()
            .map(|(name, value)| (EraString::from(name.as_str()), value.clone()))
            .collect::<Vec<_>>();
        self.set_row_nullable_era(id, &values)
    }

    pub fn set_row_nullable_era(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
    ) -> Result<usize, DataTableError> {
        self.set_row_nullable_era_with_limit(id, values, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn set_row_nullable_era_with_limit(
        &mut self,
        id: i64,
        values: &[(EraString, Option<DataValue>)],
        allocation_limit: usize,
    ) -> Result<usize, DataTableError> {
        if values.len() > MAX_DATA_TABLE_COLUMNS {
            return Err(DataTableError::Budget);
        }
        let Some(row_index) = self.row_index(id) else {
            return Err(DataTableError::MissingRow);
        };
        let staged_values = Self::row_input_allocation_bytes(
            values.iter().map(|(name, value)| (name, value.as_ref())),
            values.len(),
        )
        .and_then(|bytes| {
            bytes.checked_add(row_values_allocation_bytes(
                values.iter().map(|(_, value)| value.as_ref()),
            )?)
        })
        .ok_or(DataTableError::Budget)?;
        if !self.can_stage_row(row_index, staged_values) {
            return Err(DataTableError::Budget);
        }
        let mut row = self.rows[row_index].clone();
        self.set_row_values(&mut row, values)?;
        self.validate_row_unique(&row, Some(row_index), false)?;
        if !self.within_row_allocation_budget(&self.rows[row_index], &row, allocation_limit) {
            return Err(DataTableError::Budget);
        }
        self.rows[row_index] = row;
        if !values.is_empty() {
            self.clear_select_indexes();
        }
        self.refresh_constraint_conflict();
        Ok(values.len())
    }

    pub fn remove_row(&mut self, id: i64) -> bool {
        let Some(index) = self.row_index(id) else {
            return false;
        };
        self.rows.remove(index);
        self.clear_select_indexes();
        self.refresh_constraint_conflict();
        true
    }

    pub(crate) fn clear_rows(&mut self) {
        self.rows.clear();
        self.clear_select_indexes();
        self.constraint_conflict = false;
    }

    pub fn contains_row(&self, id: i64) -> bool {
        self.row_index(id).is_some()
    }

    pub(crate) fn row_id_at(&self, row: i64, as_id: bool) -> Option<i64> {
        let index = if as_id {
            self.row_index(row)?
        } else {
            usize::try_from(row).ok()?
        };
        match self.rows.get(index)?.values.first()?.as_ref()? {
            DataValue::Int(id) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn row_by_id(&self, id: i64) -> Option<&DataRow> {
        self.rows.get(self.row_index(id)?)
    }

    pub(crate) fn removed_row_budget(
        &self,
        ids: Option<&HashSet<i64>>,
    ) -> Option<(usize, usize, usize)> {
        let mut removed = 0_usize;
        let mut cells = 0_usize;
        let mut bytes = 0_usize;
        for row in &self.rows {
            let selected = ids.is_none_or(|ids| {
                row.values
                    .first()
                    .and_then(Option::as_ref)
                    .is_some_and(|value| matches!(value, DataValue::Int(id) if ids.contains(id)))
            });
            if selected {
                removed = removed.checked_add(1)?;
                cells = cells.checked_add(row.values.len())?;
                bytes = bytes.checked_add(row.allocation_bytes()?)?;
            }
        }
        if removed != 0 && removed == self.rows.len() {
            bytes = bytes.checked_add(ALLOCATION_OVERHEAD)?;
        }
        Some((removed, cells, bytes))
    }

    pub(crate) fn validate_detached_row(&self, row: &DataRow) -> bool {
        row.values.len() == self.columns.len()
            && self.columns.iter().zip(&row.values).all(|(column, value)| {
                value.as_ref().is_none_or(|value| {
                    column.kind.convert(value).as_ref() == Ok(value)
                        && match value {
                            DataValue::DateTime(value) => {
                                valid_datetime_mode(*value, column.date_time_mode, &self.timezone)
                            }
                            _ => true,
                        }
                })
            })
    }

    pub(crate) fn writable_column_kind(
        &self,
        name: &EraString,
    ) -> Result<DataKind, DataTableError> {
        Ok(self.columns[self.writable_column_index_era(name)?].kind)
    }

    pub(crate) fn prepare_detached_cell(
        &self,
        column: &EraString,
        value: Option<&DataValue>,
    ) -> Result<(usize, Option<DataValue>), DataTableError> {
        let index = self.writable_column_index_era(column)?;
        let converted = value
            .map(|value| self.convert_assignment_value(index, value))
            .transpose()?
            .map(DataValue::into_row_value);
        Ok((index, converted))
    }

    fn convert_assignment_value(
        &self,
        index: usize,
        value: &DataValue,
    ) -> Result<DataValue, DataTableError> {
        let kind = self.columns[index].kind;
        match (kind, value) {
            (DataKind::String, DataValue::Int(value)) => {
                Ok(DataValue::String(value.to_string().into()))
            }
            (
                DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64,
                DataValue::String(value),
            ) => {
                let value = value
                    .as_str()
                    .and_then(|value| value.trim().parse::<i64>().ok())
                    .ok_or(DataTableError::Type)?;
                let valid = match kind {
                    DataKind::Int8 => i8::try_from(value).is_ok(),
                    DataKind::Int16 => i16::try_from(value).is_ok(),
                    DataKind::Int32 => i32::try_from(value).is_ok(),
                    DataKind::Int64 => true,
                    _ => unreachable!(),
                };
                if valid {
                    Ok(DataValue::Int(value))
                } else {
                    Err(DataTableError::Type)
                }
            }
            _ => self.convert_column_value(index, value),
        }
    }

    pub fn remove_rows(&mut self, ids: &[i64]) -> usize {
        let ids = ids.iter().copied().collect::<HashSet<_>>();
        let before = self.rows.len();
        self.rows.retain(|row| {
            !row.values
                .first()
                .and_then(Option::as_ref)
                .is_some_and(|value| matches!(value, DataValue::Int(id) if ids.contains(id)))
        });
        let removed = before - self.rows.len();
        if removed != 0 {
            self.clear_select_indexes();
            self.refresh_constraint_conflict();
        }
        removed
    }

    pub fn cell(&self, row: i64, column: &str, as_id: bool) -> Option<&Option<DataValue>> {
        self.cell_era(row, &EraString::from(column), as_id)
    }

    pub fn cell_era(
        &self,
        row: i64,
        column: &EraString,
        as_id: bool,
    ) -> Option<&Option<DataValue>> {
        let row = if as_id {
            self.row_index(row)
        } else {
            usize::try_from(row)
                .ok()
                .filter(|index| *index < self.rows.len())
        }?;
        let column = self.column_index_era(column)?;
        self.rows[row].values.get(column)
    }

    pub fn set_cell(
        &mut self,
        row: i64,
        column: &str,
        value: Option<&DataValue>,
        as_id: bool,
    ) -> Result<(), DataTableError> {
        self.set_cell_era(row, &EraString::from(column), value, as_id)
    }

    pub fn set_cell_era(
        &mut self,
        row: i64,
        column: &EraString,
        value: Option<&DataValue>,
        as_id: bool,
    ) -> Result<(), DataTableError> {
        self.set_cell_era_with_limit(row, column, value, as_id, MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn set_cell_era_with_limit(
        &mut self,
        row: i64,
        column: &EraString,
        value: Option<&DataValue>,
        as_id: bool,
        allocation_limit: usize,
    ) -> Result<(), DataTableError> {
        if column
            .as_str()
            .is_some_and(|column| column.eq_ignore_ascii_case("id"))
        {
            return Err(DataTableError::IdColumn);
        }
        let row = if as_id {
            self.row_index(row)
        } else {
            usize::try_from(row)
                .ok()
                .filter(|index| *index < self.rows.len())
        }
        .ok_or(DataTableError::MissingRow)?;
        self.set_cell_at_with_limit_cached(row, column, value, allocation_limit, &mut None)
    }

    pub(crate) fn set_cell_at_with_limit_cached(
        &mut self,
        row: usize,
        column: &EraString,
        value: Option<&DataValue>,
        allocation_limit: usize,
        allocation_bytes: &mut Option<usize>,
    ) -> Result<(), DataTableError> {
        self.set_cell_at_with_limit_indexed(
            row,
            column,
            value,
            allocation_limit,
            allocation_bytes,
            None,
        )
    }

    pub(crate) fn set_cell_at_with_limit_indexed(
        &mut self,
        row: usize,
        column: &EraString,
        value: Option<&DataValue>,
        allocation_limit: usize,
        allocation_bytes: &mut Option<usize>,
        mut index: Option<&mut DataTableIndexCache>,
    ) -> Result<(), DataTableError> {
        if column
            .as_str()
            .is_some_and(|column| column.eq_ignore_ascii_case("id"))
        {
            return Err(DataTableError::IdColumn);
        }
        if row >= self.rows.len() {
            return Err(DataTableError::MissingRow);
        }
        let column = self.writable_column_index_era(column)?;
        let extra = match value {
            Some(value) => {
                data_value_allocation_bytes(Some(value)).ok_or(DataTableError::Budget)?
            }
            None => 0,
        };
        let current_bytes = match *allocation_bytes {
            Some(bytes) => bytes,
            None => self.allocation_bytes().ok_or(DataTableError::Budget)?,
        };
        let before_bytes = row_allocation_bytes(&self.rows[row]).ok_or(DataTableError::Budget)?;
        if current_bytes
            .checked_add(before_bytes)
            .and_then(|bytes| bytes.checked_add(extra))
            .is_none_or(|bytes| bytes > MAX_DATA_TABLE_BYTES)
        {
            return Err(DataTableError::Budget);
        }
        let definition = &self.columns[column];
        let value = match value {
            Some(value) => Some(self.convert_column_value(column, value)?.into_row_value()),
            None if definition.nullable => None,
            None => return Err(DataTableError::Null),
        };
        let mut updated = self.rows[row].clone();
        updated.values[column] = value;
        if let Some(index) = &mut index {
            index.validate_update(self, row, column, &updated)?;
        } else {
            self.validate_row_unique(&updated, Some(row), false)?;
        }
        let updated_bytes = current_bytes
            .checked_sub(before_bytes)
            .and_then(|bytes| bytes.checked_add(row_allocation_bytes(&updated)?))
            .ok_or(DataTableError::Budget)?;
        if updated_bytes > allocation_limit {
            return Err(DataTableError::Budget);
        }
        let updated_bytes = updated_bytes
            .checked_sub(
                self.select_index_allocation_bytes()
                    .ok_or(DataTableError::Budget)?,
            )
            .ok_or(DataTableError::Budget)?;
        let previous = std::mem::replace(&mut self.rows[row], updated);
        if let Some(index) = index {
            index.record_update(self, row, column, &previous);
        }
        self.clear_select_indexes();
        *allocation_bytes = Some(updated_bytes);
        self.refresh_constraint_conflict();
        Ok(())
    }

    fn row_index(&self, id: i64) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.values.first() == Some(&Some(DataValue::Int(id))))
    }

    fn set_row_values(
        &self,
        row: &mut DataRow,
        values: &[(EraString, Option<DataValue>)],
    ) -> Result<(), DataTableError> {
        for (name, value) in values {
            let index = self.writable_column_index_era(name)?;
            let column = &self.columns[index];
            if value.is_none() && !column.nullable {
                return Err(DataTableError::Null);
            }
            row.values[index] = value
                .as_ref()
                .map(|value| self.convert_column_value(index, value))
                .transpose()?
                .map(DataValue::into_row_value);
        }
        Ok(())
    }

    fn writable_column_index_era(&self, name: &EraString) -> Result<usize, DataTableError> {
        let index = self
            .column_index_era(name)
            .ok_or(DataTableError::MissingColumn)?;
        if index == 0 {
            return Err(DataTableError::IdColumn);
        }
        Ok(index)
    }

    fn convert_column_value(
        &self,
        index: usize,
        value: &DataValue,
    ) -> Result<DataValue, DataTableError> {
        let column = &self.columns[index];
        let value = column.kind.convert(value)?;
        match value {
            DataValue::DateTime(value) => {
                let value = value
                    .convert_mode(column.date_time_mode, &self.timezone)
                    .ok_or(DataTableError::Type)?;
                valid_datetime_mode(value, column.date_time_mode, &self.timezone)
                    .then_some(DataValue::DateTime(value))
                    .ok_or(DataTableError::Type)
            }
            value => Ok(value),
        }
    }

    fn can_stage_row(&self, index: usize, extra_bytes: usize) -> bool {
        self.allocation_bytes()
            .and_then(|bytes| bytes.checked_add(row_allocation_bytes(&self.rows[index])?))
            .and_then(|bytes| bytes.checked_add(extra_bytes))
            .is_some_and(|bytes| bytes <= MAX_DATA_TABLE_BYTES)
    }

    fn row_input_allocation_bytes<'a>(
        mut values: impl Iterator<Item = (&'a EraString, Option<&'a DataValue>)>,
        count: usize,
    ) -> Option<usize> {
        values.try_fold(
            count
                .checked_mul(size_of::<(String, Option<DataValue>)>())?
                .checked_add(if count > 0 { ALLOCATION_OVERHEAD } else { 0 })?,
            |bytes, (name, value)| {
                bytes
                    .checked_add(era_string_allocation_bytes(name)?)?
                    .checked_add(data_value_allocation_bytes(value)?)
            },
        )
    }

    fn within_row_allocation_budget(
        &self,
        before: &DataRow,
        after: &DataRow,
        allocation_limit: usize,
    ) -> bool {
        self.allocation_bytes()
            .and_then(|bytes| bytes.checked_sub(row_allocation_bytes(before)?))
            .and_then(|bytes| bytes.checked_add(row_allocation_bytes(after)?))
            .is_some_and(|bytes| bytes <= allocation_limit)
    }

    fn within_constraint_budget(&self, row_count: usize) -> bool {
        self.columns.first().is_some_and(|id| {
            id.name == EraString::from("id") && id.kind == DataKind::Int64 && !id.nullable
        }) && self
            .constraints
            .first()
            .is_some_and(|constraint| constraint.primary_key && constraint.columns == [0])
            && !self.constraints.iter().skip(1).any(|constraint| {
                constraint.primary_key
                    || constraint.columns.is_empty()
                    || constraint
                        .columns
                        .iter()
                        .any(|&column| column >= self.columns.len())
                    || constraint
                        .columns
                        .iter()
                        .enumerate()
                        .any(|(index, column)| constraint.columns[..index].contains(column))
            })
            && self
                .constraints
                .iter()
                .try_fold(0_usize, |count, constraint| {
                    count.checked_add(constraint.columns.len())
                })
                .is_some_and(|fields| {
                    self.constraints.len() <= MAX_DATA_TABLE_CONSTRAINTS
                        && fields <= MAX_DATA_TABLE_CONSTRAINT_FIELDS
                        && row_count
                            .checked_mul(fields)
                            .is_some_and(|work| work <= MAX_DATA_TABLE_CONSTRAINT_WORK)
                })
    }

    fn validate_row_unique(
        &self,
        candidate: &DataRow,
        skip: Option<usize>,
        skip_id: bool,
    ) -> Result<(), DataTableError> {
        if !self.within_constraint_budget(self.rows.len()) {
            return Err(DataTableError::Budget);
        }
        for constraint in self.constraints.iter().skip(usize::from(skip_id)) {
            if skip
                .and_then(|index| self.rows.get(index))
                .is_some_and(|previous| {
                    constraint.columns.iter().all(|&column| {
                        data_values_equal(
                            previous.values[column].as_ref(),
                            candidate.values[column].as_ref(),
                            self.case_sensitive,
                        )
                    })
                })
            {
                continue;
            }
            if let [column] = constraint.columns.as_slice() {
                if self.rows.iter().enumerate().any(|(index, row)| {
                    Some(index) != skip
                        && data_values_equal(
                            row.values[*column].as_ref(),
                            candidate.values[*column].as_ref(),
                            self.case_sensitive,
                        )
                }) {
                    return Err(DataTableError::DuplicateValue);
                }
            } else if self.rows.iter().enumerate().any(|(index, row)| {
                Some(index) != skip
                    && constraint.columns.iter().all(|&column| {
                        data_values_equal(
                            row.values[column].as_ref(),
                            candidate.values[column].as_ref(),
                            self.case_sensitive,
                        )
                    })
            }) {
                return Err(DataTableError::DuplicateValue);
            }
        }
        Ok(())
    }
}

fn row_values_have_invalid_datetime_mode(
    rows: &[DataRow],
    column: usize,
    mode: DateTimeMode,
    timezone: &str,
) -> bool {
    rows.iter().any(|row| {
        row.values.get(column).is_some_and(|value| match value {
            Some(DataValue::DateTime(value)) => !valid_datetime_mode(*value, mode, timezone),
            None => false,
            Some(_) => true,
        })
    })
}

fn valid_datetime_mode(value: DateTimeValue, mode: DateTimeMode, timezone: &str) -> bool {
    if !(0..=3_155_378_975_999_999_999).contains(&value.ticks()) {
        return false;
    }
    let local_serialization = matches!(mode, DateTimeMode::Local | DateTimeMode::UnspecifiedLocal);
    let mode_matches = match mode {
        DateTimeMode::Local => {
            value.kind() == DateTimeKind::Local
                && value.fold().is_none_or(|fold| {
                    let Some(civil) = ticks_to_civil(value.ticks()) else {
                        return false;
                    };
                    let Ok(zone) = data_table_timezone(timezone) else {
                        return false;
                    };
                    let Some(timestamp) = timestamp_for_civil(&zone, civil, Some(fold)) else {
                        return false;
                    };
                    fold_for_timestamp(&zone, civil, timestamp) == Some(fold)
                })
        }
        DateTimeMode::Unspecified | DateTimeMode::UnspecifiedLocal => {
            value.kind() == DateTimeKind::Unspecified && value.fold().is_none()
        }
        DateTimeMode::Utc => value.kind() == DateTimeKind::Utc && value.fold().is_none(),
    };
    if !mode_matches {
        return false;
    }
    if !local_serialization {
        return true;
    }
    let Some(civil) = ticks_to_civil(value.ticks()) else {
        return false;
    };
    let Ok(zone) = data_table_timezone(timezone) else {
        return false;
    };
    let Some(timestamp) = timestamp_for_civil(&zone, civil, value.fold()) else {
        return false;
    };
    normalized_offset(&zone, timestamp).is_some()
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniqueConstraint {
    pub columns: Vec<usize>,
    pub primary_key: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DateTimeKind {
    #[default]
    Unspecified,
    Utc,
    Local,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DateTimeFold {
    Daylight,
    Standard,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DateTimeMode {
    Local,
    Unspecified,
    #[default]
    UnspecifiedLocal,
    Utc,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum UniqueValue {
    Null,
    Int(i64),
    String(Vec<u8>, Vec<(usize, u16)>),
    RawString(Vec<u16>),
    Boolean(bool),
    Single(u32),
    Double(u64),
    Decimal(i128, u32),
    DateTime(i64),
}

fn unique_value(value: Option<&DataValue>, case_sensitive: bool) -> UniqueValue {
    match value {
        None => UniqueValue::Null,
        Some(DataValue::Int(value)) => UniqueValue::Int(*value),
        Some(DataValue::String(value)) => {
            let mut key = Vec::new();
            let signature = match value {
                EraString::Utf8(value) => {
                    let value = trim_table_spaces(value);
                    data_table_collator(case_sensitive)
                        .write_sort_key_to(value, &mut key)
                        .expect("writing an ICU sort key to Vec is infallible");
                    Vec::new()
                }
                EraString::Utf16(units) => {
                    let units = trim_table_spaces_utf16(units);
                    let signature = isolated_surrogate_signature(units);
                    if case_sensitive && !signature.is_empty() {
                        return UniqueValue::RawString(units.to_vec());
                    }
                    data_table_collator(case_sensitive)
                        .write_sort_key_utf16_to(units, &mut key)
                        .expect("writing an ICU sort key to Vec is infallible");
                    signature
                }
            };
            UniqueValue::String(key, signature)
        }
        Some(DataValue::Boolean(value)) => UniqueValue::Boolean(*value),
        Some(DataValue::Single(value)) => UniqueValue::Single(normalized_f32_bits(value.get())),
        Some(DataValue::Double(value)) => UniqueValue::Double(normalized_f64_bits(value.get())),
        Some(DataValue::Decimal(value)) => {
            let (coefficient, scale) = value.normalized();
            UniqueValue::Decimal(coefficient, scale)
        }
        Some(DataValue::DateTime(value)) => UniqueValue::DateTime(value.ticks),
    }
}

fn unique_key(
    row: &DataRow,
    constraint: &UniqueConstraint,
    case_sensitive: bool,
) -> Option<Vec<UniqueValue>> {
    constraint
        .columns
        .iter()
        .map(|&column| {
            row.values
                .get(column)
                .map(|value| unique_value(value.as_ref(), case_sensitive))
        })
        .collect()
}

fn data_values_equal(
    left: Option<&DataValue>,
    right: Option<&DataValue>,
    case_sensitive: bool,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(DataValue::Int(left)), Some(DataValue::Int(right))) => left == right,
        (Some(DataValue::String(left)), Some(DataValue::String(right))) => {
            data_table_string_compare(left, right, case_sensitive) == std::cmp::Ordering::Equal
        }
        (Some(DataValue::Boolean(left)), Some(DataValue::Boolean(right))) => left == right,
        (Some(DataValue::Single(left)), Some(DataValue::Single(right))) => {
            normalized_f32_bits(left.get()) == normalized_f32_bits(right.get())
        }
        (Some(DataValue::Double(left)), Some(DataValue::Double(right))) => {
            normalized_f64_bits(left.get()) == normalized_f64_bits(right.get())
        }
        (Some(DataValue::Decimal(left)), Some(DataValue::Decimal(right))) => {
            left.normalized() == right.normalized()
        }
        (Some(DataValue::DateTime(left)), Some(DataValue::DateTime(right))) => {
            left.ticks() == right.ticks()
        }
        _ => false,
    }
}

fn normalized_f32_bits(value: f32) -> u32 {
    if value.is_nan() {
        f32::NAN.to_bits()
    } else if value == 0.0 {
        0
    } else {
        value.to_bits()
    }
}

fn normalized_f64_bits(value: f64) -> u64 {
    if value.is_nan() {
        f64::NAN.to_bits()
    } else if value == 0.0 {
        0
    } else {
        value.to_bits()
    }
}

fn string_allocation_bytes(length: usize) -> Option<usize> {
    if length == 0 {
        Some(0)
    } else {
        length.checked_add(ALLOCATION_OVERHEAD)
    }
}

pub(crate) fn era_string_allocation_bytes(value: &EraString) -> Option<usize> {
    let bytes = match value {
        EraString::Utf8(value) => value.len(),
        EraString::Utf16(value) => value.len().checked_mul(size_of::<u16>())?,
    };
    string_allocation_bytes(bytes)
}

pub(crate) fn data_value_allocation_bytes(value: Option<&DataValue>) -> Option<usize> {
    match value {
        Some(DataValue::String(value)) => era_string_allocation_bytes(value),
        _ => Some(0),
    }
}

fn row_values_allocation_bytes<'a>(
    mut values: impl Iterator<Item = Option<&'a DataValue>>,
) -> Option<usize> {
    values.try_fold(0_usize, |bytes, value| {
        bytes.checked_add(data_value_allocation_bytes(value)?)
    })
}

fn vec_allocation_bytes<T>(length: usize) -> Option<usize> {
    if length == 0 {
        Some(0)
    } else {
        length
            .checked_mul(size_of::<T>())?
            .checked_add(ALLOCATION_OVERHEAD)
    }
}

fn select_index_allocation_bytes(indexes: &[Vec<(u32, bool)>]) -> Option<usize> {
    indexes.iter().try_fold(
        vec_allocation_bytes::<Vec<(u32, bool)>>(indexes.len())?,
        |bytes, index| bytes.checked_add(vec_allocation_bytes::<(u32, bool)>(index.len())?),
    )
}

fn row_layout_bytes(column_count: usize) -> Option<usize> {
    size_of::<DataRow>().checked_add(vec_allocation_bytes::<Option<DataValue>>(column_count)?)
}

pub(crate) fn row_allocation_bytes(row: &DataRow) -> Option<usize> {
    row.values.iter().try_fold(
        size_of::<DataRow>()
            .checked_add(vec_allocation_bytes::<Option<DataValue>>(row.values.len())?)?,
        |bytes, value| bytes.checked_add(data_value_allocation_bytes(value.as_ref())?),
    )
}

fn row_payload_bytes(row: &DataRow) -> Option<usize> {
    row.values.iter().try_fold(
        vec_allocation_bytes::<Option<DataValue>>(row.values.len())?,
        |bytes, value| bytes.checked_add(data_value_allocation_bytes(value.as_ref())?),
    )
}

fn estimate_allocation_bytes(
    timezone: &str,
    columns: &[DataColumn],
    constraints: &[UniqueConstraint],
    rows: &[DataRow],
) -> Option<usize> {
    let mut bytes = size_of::<DataTable>()
        .checked_add(string_allocation_bytes(timezone.len())?)?
        .checked_add(vec_allocation_bytes::<DataColumn>(columns.len())?)?
        .checked_add(vec_allocation_bytes::<UniqueConstraint>(constraints.len())?)?
        .checked_add(vec_allocation_bytes::<DataRow>(rows.len())?)?;
    for column in columns {
        bytes = bytes
            .checked_add(era_string_allocation_bytes(&column.name)?)?
            .checked_add(data_value_allocation_bytes(column.default.as_ref())?)?;
    }
    for constraint in constraints {
        bytes = bytes.checked_add(vec_allocation_bytes::<usize>(constraint.columns.len())?)?;
    }
    for row in rows {
        bytes = bytes.checked_add(row_payload_bytes(row)?)?;
    }
    Some(bytes)
}

pub(crate) fn compare_text(left: &str, right: &str, case_sensitive: bool) -> std::cmp::Ordering {
    data_table_collator(case_sensitive).compare(left, right)
}

fn trim_table_spaces(value: &str) -> &str {
    value.trim_end_matches([' ', '\u{3000}'])
}

fn trim_table_spaces_utf16(value: &[u16]) -> &[u16] {
    let end = value
        .iter()
        .rposition(|unit| !matches!(unit, 0x0020 | 0x3000))
        .map_or(0, |index| index + 1);
    &value[..end]
}

fn data_table_string_compare(
    left: &EraString,
    right: &EraString,
    case_sensitive: bool,
) -> std::cmp::Ordering {
    match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => compare_text(
            trim_table_spaces(left),
            trim_table_spaces(right),
            case_sensitive,
        ),
        _ => {
            let left = left.to_utf16();
            let right = right.to_utf16();
            compare_utf16_strings(
                trim_table_spaces_utf16(&left),
                trim_table_spaces_utf16(&right),
                case_sensitive,
            )
        }
    }
}

fn column_name_compare(
    left: &EraString,
    right: &EraString,
    case_sensitive: bool,
) -> std::cmp::Ordering {
    match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => compare_text(left, right, case_sensitive),
        _ => compare_utf16_strings(&left.to_utf16(), &right.to_utf16(), case_sensitive),
    }
}

fn compare_utf16_strings(left: &[u16], right: &[u16], case_sensitive: bool) -> std::cmp::Ordering {
    let left_signature = isolated_surrogate_signature(left);
    let right_signature = isolated_surrogate_signature(right);
    if case_sensitive && (!left_signature.is_empty() || !right_signature.is_empty()) {
        left.cmp(right)
    } else {
        data_table_collator(case_sensitive)
            .compare_utf16(left, right)
            .then_with(|| left_signature.cmp(&right_signature))
    }
}

fn isolated_surrogate_signature(units: &[u16]) -> Vec<(usize, u16)> {
    let mut signature = Vec::new();
    let mut index = 0;
    while let Some(&unit) = units.get(index) {
        let paired = (0xd800..=0xdbff).contains(&unit)
            && units
                .get(index + 1)
                .is_some_and(|next| (0xdc00..=0xdfff).contains(next));
        if paired {
            index += 2;
        } else {
            if (0xd800..=0xdfff).contains(&unit) {
                signature.push((index, unit));
            }
            index += 1;
        }
    }
    signature
}

fn data_table_collator(case_sensitive: bool) -> &'static CollatorBorrowed<'static> {
    static SENSITIVE: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    static INSENSITIVE: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    let collator = if case_sensitive {
        &SENSITIVE
    } else {
        &INSENSITIVE
    };
    collator.get_or_init(|| {
        let mut options = CollatorOptions::default();
        options.strength = Some(if case_sensitive {
            Strength::Tertiary
        } else {
            Strength::Secondary
        });
        Collator::try_new(CollatorPreferences::default(), options)
            .expect("ICU root collation data must be available")
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataTableError {
    Budget,
    DuplicateId,
    DuplicateValue,
    IdColumn,
    IdOverflow,
    MissingColumn,
    MissingRow,
    Null,
    Type,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DataColumn {
    pub name: EraString,
    pub kind: DataKind,
    pub nullable: bool,
    pub default: Option<DataValue>,
    #[serde(default)]
    pub date_time_mode: DateTimeMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DataKind {
    Int8,
    Int16,
    Int32,
    Int64,
    String,
    Boolean,
    Single,
    Double,
    Decimal,
    DateTime,
}

pub(crate) fn parse_boolean_word(value: &str) -> Option<bool> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

impl DataKind {
    pub fn from_code(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::Int8),
            2 => Some(Self::Int16),
            3 => Some(Self::Int32),
            4 => Some(Self::Int64),
            5 => Some(Self::String),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "int8" => Some(Self::Int8),
            "int16" => Some(Self::Int16),
            "int32" => Some(Self::Int32),
            "int64" => Some(Self::Int64),
            "string" => Some(Self::String),
            _ => None,
        }
    }

    pub const fn code(self) -> i64 {
        match self {
            Self::Int8 => 1,
            Self::Int16 => 2,
            Self::Int32 => 3,
            Self::Int64 => 4,
            Self::String => 5,
            Self::Boolean | Self::Single | Self::Double | Self::Decimal | Self::DateTime => {
                i64::MAX
            }
        }
    }

    pub fn convert(self, value: &DataValue) -> Result<DataValue, DataTableError> {
        match (self, value) {
            (Self::String, DataValue::String(value)) => Ok(DataValue::String(value.clone())),
            (Self::Int8, DataValue::Int(value)) => Ok(DataValue::Int(
                (*value).clamp(i64::from(i8::MIN), i64::from(i8::MAX)),
            )),
            (Self::Int16, DataValue::Int(value)) => Ok(DataValue::Int(
                (*value).clamp(i64::from(i16::MIN), i64::from(i16::MAX)),
            )),
            (Self::Int32, DataValue::Int(value)) => Ok(DataValue::Int(
                (*value).clamp(i64::from(i32::MIN), i64::from(i32::MAX)),
            )),
            (Self::Int64, DataValue::Int(value)) => Ok(DataValue::Int(*value)),
            (Self::Boolean, DataValue::Boolean(value)) => Ok(DataValue::Boolean(*value)),
            (Self::Boolean, DataValue::Int(value)) => Ok(DataValue::Boolean(*value != 0)),
            (Self::Boolean, DataValue::String(value)) => {
                parse_boolean_word(&value.to_string_lossy())
                    .map(DataValue::Boolean)
                    .ok_or(DataTableError::Type)
            }
            (Self::Single, DataValue::Single(value)) => Ok(DataValue::Single(*value)),
            (Self::Single, DataValue::Int(value)) => {
                Ok(DataValue::Single(Float32Value::new(*value as f32)))
            }
            (Self::Single, DataValue::String(value)) => parse_single(&value.to_string_lossy())
                .map(Float32Value::new)
                .map(DataValue::Single)
                .ok_or(DataTableError::Type),
            (Self::Double, DataValue::Double(value)) => Ok(DataValue::Double(*value)),
            (Self::Double, DataValue::Single(value)) => {
                Ok(DataValue::Double(Float64Value::new(f64::from(value.get()))))
            }
            (Self::Double, DataValue::Int(value)) => {
                Ok(DataValue::Double(Float64Value::new(*value as f64)))
            }
            (Self::Double, DataValue::String(value)) => parse_float(&value.to_string_lossy())
                .map(Float64Value::new)
                .map(DataValue::Double)
                .ok_or(DataTableError::Type),
            (Self::Decimal, DataValue::Decimal(value)) => Ok(DataValue::Decimal(*value)),
            (Self::Decimal, DataValue::Int(value)) => DecimalValue::new(i128::from(*value), 0)
                .map(DataValue::Decimal)
                .ok_or(DataTableError::Type),
            (Self::Decimal, DataValue::String(value)) => {
                DecimalValue::parse(&value.to_string_lossy())
                    .map(DataValue::Decimal)
                    .ok_or(DataTableError::Type)
            }
            (Self::DateTime, DataValue::DateTime(value)) => Ok(DataValue::DateTime(*value)),
            (Self::DateTime, DataValue::String(value)) => {
                DateTimeValue::parse(&value.to_string_lossy())
                    .map(DataValue::DateTime)
                    .ok_or(DataTableError::Type)
            }
            _ => Err(DataTableError::Type),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DataRow {
    pub values: Vec<Option<DataValue>>,
}

impl DataRow {
    pub(crate) fn allocation_bytes(&self) -> Option<usize> {
        row_allocation_bytes(self)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum DataValue {
    Int(i64),
    String(EraString),
    Boolean(bool),
    Single(Float32Value),
    Double(Float64Value),
    Decimal(DecimalValue),
    DateTime(DateTimeValue),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Float32Value(u32);

impl DataValue {
    pub(crate) fn into_row_value(self) -> Self {
        match self {
            Self::Single(value) if value.get() == 0.0 => Self::Single(Float32Value::new(0.0)),
            Self::Double(value) if value.get() == 0.0 => Self::Double(Float64Value::new(0.0)),
            value => value,
        }
    }
}

impl Float32Value {
    pub fn new(value: f32) -> Self {
        Self(value.to_bits())
    }

    pub fn get(self) -> f32 {
        f32::from_bits(self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Float64Value(u64);

impl Float64Value {
    pub fn new(value: f64) -> Self {
        Self(value.to_bits())
    }

    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DecimalValue {
    coefficient: i128,
    scale: u32,
}

const MAX_DECIMAL_COEFFICIENT: i128 = 79_228_162_514_264_337_593_543_950_335;
const MAX_DECIMAL_COEFFICIENT_DIGITS: &str = "79228162514264337593543950335";

impl DecimalValue {
    pub fn parse(source: &str) -> Option<Self> {
        let source = source.trim();
        let (negative, source) = split_decimal_sign(source);
        let (whole, fraction) = source.split_once('.').unwrap_or((source, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|value| value.is_ascii_digit())
        {
            return None;
        }
        let integer = whole.trim_start_matches('0');
        if integer.len() > MAX_DECIMAL_COEFFICIENT_DIGITS.len()
            || (integer.len() == MAX_DECIMAL_COEFFICIENT_DIGITS.len()
                && integer > MAX_DECIMAL_COEFFICIENT_DIGITS)
        {
            return None;
        }
        let digits = format!("{whole}{fraction}");
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Some(Self {
                coefficient: 0,
                scale: fraction.len().min(28) as u32,
            });
        }
        let maximum_scale = fraction.len().min(28);
        for scale in (0..=maximum_scale).rev() {
            let rounded = round_decimal_digits(digits, fraction.len() - scale)?;
            if rounded.len() > 29 {
                continue;
            }
            let magnitude = rounded.parse::<u128>().ok()?;
            if magnitude > MAX_DECIMAL_COEFFICIENT as u128 {
                continue;
            }
            let mut coefficient = i128::try_from(magnitude).ok()?;
            if negative {
                coefficient = coefficient.checked_neg()?;
            }
            return Self::new(coefficient, scale as u32);
        }
        None
    }

    pub fn new(coefficient: i128, scale: u32) -> Option<Self> {
        (scale <= 28 && coefficient.unsigned_abs() <= MAX_DECIMAL_COEFFICIENT as u128)
            .then_some(Self { coefficient, scale })
    }

    pub(crate) fn from_binary_float(value: f64, single: bool) -> Option<Self> {
        if !Self::float_in_range(value) {
            return None;
        }
        let (places, leading) = if single { (6, 1e6) } else { (14, 1e14) };
        if (leading..leading * 10.0).contains(&value.abs()) {
            return Self::new(value.round_ties_even() as i128, 0);
        }

        // Start at the upper end of the binary interval. Scaling in two steps preserves rounding across powers of ten.
        let upper_log2 = (value.abs().to_bits() >> 52) as i32 - 1022;
        let decade = (f64::from(upper_log2) * std::f64::consts::LOG10_2).floor() as i32;
        let mut unit = (decade - places).max(-28);
        let factor = pow10(unit.unsigned_abs())? as f64;
        let mut count = if unit > 0 {
            value / factor
        } else {
            value * factor
        };
        if count.abs() < leading && unit > -28 {
            count *= 10.0;
            unit -= 1;
        }

        let rounded = count.round_ties_even() as i128;
        if rounded == 0 {
            return Self::new(0, 0);
        }
        if unit >= 0 {
            return Self::new(rounded * pow10(unit as u32)?, 0);
        }
        let scale = unit.unsigned_abs();
        Some(Self::new(rounded, scale)?.trim_zeros(scale.saturating_sub(places as u32)))
    }

    pub(crate) fn parse_dotnet_float(source: &str) -> Option<Self> {
        let source = source.trim();
        let (negative, source) = split_decimal_sign(source);
        let (mantissa, exponent) = source
            .split_once(['e', 'E'])
            .map_or((source, 0), |(mantissa, exponent)| {
                (mantissa, exponent.parse::<i32>().ok().unwrap_or(i32::MIN))
            });
        if exponent == i32::MIN {
            return None;
        }
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|value| value.is_ascii_digit())
        {
            return None;
        }
        let mut digits = whole.to_owned();
        digits.push_str(fraction);
        let first = digits.as_bytes().iter().position(|digit| *digit != b'0');
        let Some(first) = first else {
            return Some(Self {
                coefficient: 0,
                scale: 0,
            });
        };
        let digits = &digits[first..];
        let scale = i64::from(fraction.len() as u32) - i64::from(exponent);
        let coefficient = digits.parse::<i128>().ok()?;
        let coefficient = if negative { -coefficient } else { coefficient };
        if scale <= 0 {
            let power = u32::try_from(scale.unsigned_abs()).ok()?;
            return coefficient
                .checked_mul(pow10(power)?)
                .and_then(|coefficient| fit_decimal(coefficient, 0));
        }
        let value = fit_decimal(coefficient, u32::try_from(scale).ok()?)?;
        if value.coefficient == 0 {
            Self::new(0, 0)
        } else {
            Some(value)
        }
    }

    pub(crate) fn float_in_range(value: f64) -> bool {
        value.is_finite() && value.abs() < MAX_DECIMAL_COEFFICIENT as f64
    }

    pub fn is_zero(self) -> bool {
        self.coefficient == 0
    }

    fn trim_zeros(mut self, minimum_scale: u32) -> Self {
        while self.scale > minimum_scale && self.coefficient % 10 == 0 {
            self.coefficient /= 10;
            self.scale -= 1;
        }
        self
    }

    fn normalized(self) -> (i128, u32) {
        let value = self.trim_zeros(0);
        (value.coefficient, value.scale)
    }

    fn align(self, other: Self) -> Option<(i128, i128, u32)> {
        let scale = self.scale.max(other.scale);
        let left = self.coefficient.checked_mul(pow10(scale - self.scale)?)?;
        let right = other.coefficient.checked_mul(pow10(scale - other.scale)?)?;
        Some((left, right, scale))
    }

    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.checked_add_sub(other, false)
    }

    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.checked_add_sub(other, true)
    }

    fn checked_add_sub(self, other: Self, subtract: bool) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let left = WideMagnitude::from_u128(self.coefficient.unsigned_abs())
            .scale_by_power10(scale - self.scale)?;
        let right = WideMagnitude::from_u128(other.coefficient.unsigned_abs())
            .scale_by_power10(scale - other.scale)?;
        let right_negative = (other.coefficient < 0) != subtract;
        let (magnitude, negative) = match (self.coefficient < 0, right_negative) {
            (left_negative, right_negative) if left_negative == right_negative => {
                (left.add(right)?, left_negative)
            }
            (left_negative, _) if left >= right => (left.sub(right), left_negative),
            (_, right_negative) => (right.sub(left), right_negative),
        };
        fit_wide_decimal(magnitude, scale, negative)
    }

    pub fn checked_mul(self, other: Self) -> Option<Self> {
        let scale = self.scale.checked_add(other.scale)?;
        let product = WideMagnitude::multiply(
            self.coefficient.unsigned_abs(),
            other.coefficient.unsigned_abs(),
        );
        fit_wide_decimal(
            product,
            scale,
            self.coefficient.signum() != other.coefficient.signum(),
        )
    }

    pub fn checked_div(self, other: Self) -> Option<Self> {
        if other.coefficient == 0 {
            return None;
        }
        let left = self.coefficient.unsigned_abs();
        let right = other.coefficient.unsigned_abs();
        let exponent = other.scale as i32 - self.scale as i32;
        let minimum_scale = exponent.saturating_neg().max(0) as u32;
        for scale in (minimum_scale..=28).rev() {
            let digits = exponent + scale as i32;
            debug_assert!(digits >= 0);
            let Some(coefficient) = divide_scaled_decimal(left, right, digits as u32) else {
                continue;
            };
            if coefficient > MAX_DECIMAL_COEFFICIENT as u128 {
                continue;
            }
            let coefficient = i128::try_from(coefficient).ok()?;
            let coefficient = if self.coefficient.signum() != other.coefficient.signum() {
                coefficient.checked_neg()?
            } else {
                coefficient
            };
            return Some(Self::new(coefficient, scale)?.trim_zeros(minimum_scale));
        }
        None
    }

    pub fn checked_rem(self, other: Self) -> Option<Self> {
        let (left, right, scale) = self.align(other)?;
        (right != 0)
            .then(|| left.checked_rem(right))
            .flatten()
            .and_then(|value| Self::new(value, scale))
    }

    pub fn checked_neg(self) -> Option<Self> {
        Self::new(self.coefficient.checked_neg()?, self.scale)
    }

    pub fn cmp_value(self, other: Self) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering;

        let left_sign = self.coefficient.signum();
        let right_sign = other.coefficient.signum();
        if left_sign != right_sign {
            return Some(left_sign.cmp(&right_sign));
        }
        if left_sign == 0 {
            return Some(Ordering::Equal);
        }
        let left = self.coefficient.unsigned_abs().to_string();
        let right = other.coefficient.unsigned_abs().to_string();
        let left_exponent = left.len() as i32 - self.scale as i32;
        let right_exponent = right.len() as i32 - other.scale as i32;
        let magnitude = left_exponent.cmp(&right_exponent).then_with(|| {
            (0..left.len().max(right.len()))
                .map(|index| (left.as_bytes().get(index), right.as_bytes().get(index)))
                .find_map(|(left, right)| {
                    let order = left
                        .copied()
                        .unwrap_or(b'0')
                        .cmp(&right.copied().unwrap_or(b'0'));
                    (order != Ordering::Equal).then_some(order)
                })
                .unwrap_or(Ordering::Equal)
        });
        Some(if left_sign < 0 {
            magnitude.reverse()
        } else {
            magnitude
        })
    }

    pub fn round_to_i64(self) -> Option<i64> {
        let divisor = pow10(self.scale)?;
        let quotient = self.coefficient / divisor;
        let remainder = self.coefficient.unsigned_abs() % divisor as u128;
        let doubled_remainder = remainder.checked_mul(2)?;
        let rounded = if doubled_remainder > divisor as u128
            || doubled_remainder == divisor as u128 && quotient % 2 != 0
        {
            quotient.checked_add(if self.coefficient < 0 { -1 } else { 1 })?
        } else {
            quotient
        };
        i64::try_from(rounded).ok()
    }

    pub(crate) fn trunc_to_i64(self) -> Option<i64> {
        let divisor = pow10(self.scale)?;
        i64::try_from(self.coefficient / divisor).ok()
    }
}

impl std::fmt::Display for DecimalValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.scale == 0 {
            return write!(formatter, "{}", self.coefficient);
        }
        let negative = self.coefficient < 0;
        let digits = self.coefficient.unsigned_abs().to_string();
        let scale = self.scale as usize;
        if negative {
            formatter.write_str("-")?;
        }
        if digits.len() <= scale {
            write!(formatter, "0.{:0>width$}", digits, width = scale)
        } else {
            let split = digits.len() - scale;
            write!(formatter, "{}.{}", &digits[..split], &digits[split..])
        }
    }
}

fn pow10(power: u32) -> Option<i128> {
    10_i128.checked_pow(power)
}

fn split_decimal_sign(source: &str) -> (bool, &str) {
    if let Some(value) = source.strip_prefix('-') {
        (true, value)
    } else if let Some(value) = source.strip_prefix('+') {
        (false, value)
    } else {
        (false, source)
    }
}

fn round_decimal_digits(digits: &str, drop: usize) -> Option<String> {
    if drop == 0 {
        return Some(digits.to_owned());
    }
    let keep_len = digits.len().saturating_sub(drop);
    let mut rounded = digits[..keep_len].to_owned();
    let round_up = if drop > digits.len() {
        false
    } else {
        let discarded = &digits[keep_len..];
        let first = discarded.as_bytes()[0];
        first > b'5'
            || (first == b'5' && discarded[1..].bytes().any(|digit| digit != b'0'))
            || (first == b'5'
                && discarded[1..].bytes().all(|digit| digit == b'0')
                && rounded
                    .as_bytes()
                    .last()
                    .is_some_and(|digit| !(digit - b'0').is_multiple_of(2)))
    };
    if round_up {
        let mut bytes = rounded.into_bytes();
        let mut carry = true;
        for digit in bytes.iter_mut().rev() {
            if !carry {
                break;
            }
            if *digit == b'9' {
                *digit = b'0';
            } else {
                *digit += 1;
                carry = false;
            }
        }
        if carry {
            bytes.insert(0, b'1');
        }
        rounded = String::from_utf8(bytes).ok()?;
    }
    if rounded.is_empty() {
        rounded.push('0');
    }
    Some(rounded)
}

fn divide_scaled_decimal(numerator: u128, denominator: u128, digits: u32) -> Option<u128> {
    let mut quotient = numerator.checked_div(denominator)?;
    let mut remainder = numerator.checked_rem(denominator)?;
    for _ in 0..digits {
        let shifted = remainder.checked_mul(10)?;
        quotient = quotient
            .checked_mul(10)?
            .checked_add(shifted / denominator)?;
        remainder = shifted % denominator;
    }
    let doubled = remainder.checked_mul(2)?;
    if doubled > denominator || (doubled == denominator && quotient % 2 != 0) {
        quotient = quotient.checked_add(1)?;
    }
    Some(quotient)
}

fn round_divide(value: i128, divisor: i128) -> Option<i128> {
    let quotient = value / divisor;
    let remainder = value.unsigned_abs() % divisor as u128;
    let doubled = remainder.checked_mul(2)?;
    if doubled > divisor as u128 || (doubled == divisor as u128 && quotient % 2 != 0) {
        quotient.checked_add(if value < 0 { -1 } else { 1 })
    } else {
        Some(quotient)
    }
}

fn fit_decimal(coefficient: i128, scale: u32) -> Option<DecimalValue> {
    let maximum_scale = scale.min(28);
    for target_scale in (0..=maximum_scale).rev() {
        let coefficient = round_scale(coefficient, scale - target_scale)?;
        if coefficient.unsigned_abs() <= MAX_DECIMAL_COEFFICIENT as u128 {
            return DecimalValue::new(coefficient, target_scale);
        }
    }
    None
}

const WIDE_LIMBS: usize = 8;
const WIDE_BASE: u64 = 1_000_000_000;

#[derive(Clone, Copy)]
struct WideMagnitude {
    limbs: [u32; WIDE_LIMBS],
}

impl WideMagnitude {
    fn from_u128(value: u128) -> Self {
        let mut limbs = [0_u32; WIDE_LIMBS];
        let mut value = value;
        for limb in &mut limbs[..4] {
            *limb = (value % WIDE_BASE as u128) as u32;
            value /= WIDE_BASE as u128;
        }
        Self { limbs }
    }

    fn multiply(left: u128, right: u128) -> Self {
        let left_limbs = Self::from_u128(left).limbs;
        let right_limbs = Self::from_u128(right).limbs;

        let mut result = Self {
            limbs: [0; WIDE_LIMBS],
        };
        for (index, &left_limb) in left_limbs[..4].iter().enumerate() {
            let mut carry = 0_u64;
            for (right_index, &right_limb) in right_limbs[..4].iter().enumerate() {
                let slot = index + right_index;
                let value = result.limbs[slot] as u64
                    + u64::from(left_limb) * u64::from(right_limb)
                    + carry;
                result.limbs[slot] = (value % WIDE_BASE) as u32;
                carry = value / WIDE_BASE;
            }
            let mut slot = index + 4;
            while carry != 0 {
                let value = result.limbs[slot] as u64 + carry;
                result.limbs[slot] = (value % WIDE_BASE) as u32;
                carry = value / WIDE_BASE;
                slot += 1;
            }
        }
        result
    }

    fn scale_by_power10(mut self, exponent: u32) -> Option<Self> {
        for _ in 0..exponent / 9 {
            if !self.multiply_small(WIDE_BASE as u32) {
                return None;
            }
        }
        let remainder = exponent % 9;
        if remainder != 0 && !self.multiply_small(10_u32.pow(remainder)) {
            return None;
        }
        Some(self)
    }

    fn multiply_small(&mut self, multiplier: u32) -> bool {
        let mut carry = 0_u64;
        for limb in &mut self.limbs {
            let value = u64::from(*limb) * u64::from(multiplier) + carry;
            *limb = (value % WIDE_BASE) as u32;
            carry = value / WIDE_BASE;
        }
        carry == 0
    }

    fn add(self, other: Self) -> Option<Self> {
        let mut result = Self {
            limbs: [0; WIDE_LIMBS],
        };
        let mut carry = 0_u64;
        for (index, limb) in result.limbs.iter_mut().enumerate() {
            let value = u64::from(self.limbs[index]) + u64::from(other.limbs[index]) + carry;
            *limb = (value % WIDE_BASE) as u32;
            carry = value / WIDE_BASE;
        }
        (carry == 0).then_some(result)
    }

    fn sub(self, other: Self) -> Self {
        debug_assert!(self >= other);
        let mut result = Self {
            limbs: [0; WIDE_LIMBS],
        };
        let mut borrow = 0_i64;
        for (index, limb) in result.limbs.iter_mut().enumerate() {
            let value = i64::from(self.limbs[index]) - i64::from(other.limbs[index]) - borrow;
            if value < 0 {
                *limb = (value + WIDE_BASE as i64) as u32;
                borrow = 1;
            } else {
                *limb = value as u32;
                borrow = 0;
            }
        }
        result
    }

    fn divide_small(&mut self, divisor: u32) {
        let mut remainder = 0_u64;
        for limb in self.limbs.iter_mut().rev() {
            let value = remainder * WIDE_BASE + u64::from(*limb);
            *limb = (value / u64::from(divisor)) as u32;
            remainder = value % u64::from(divisor);
        }
    }

    fn divide_power10(mut self, exponent: u32) -> (Self, bool) {
        let original = self;
        for _ in 0..exponent / 9 {
            self.divide_small(WIDE_BASE as u32);
        }
        let remainder_digits = exponent % 9;
        if remainder_digits != 0 {
            self.divide_small(10_u32.pow(remainder_digits));
        }
        let round_digit = exponent
            .checked_sub(1)
            .map_or(0, |position| original.decimal_digit(position));
        let round_up = round_digit > 5
            || (round_digit == 5
                && (original.has_nonzero_decimal_below(exponent - 1)
                    || !self.limbs[0].is_multiple_of(2)));
        (self, round_up)
    }

    fn decimal_digit(&self, position: u32) -> u32 {
        let limb = (position / 9) as usize;
        if limb >= WIDE_LIMBS {
            return 0;
        }
        let offset = position % 9;
        self.limbs[limb] / 10_u32.pow(offset) % 10
    }

    fn has_nonzero_decimal_below(&self, position: u32) -> bool {
        (0..position).any(|index| self.decimal_digit(index) != 0)
    }

    fn add_one(&mut self) -> bool {
        for limb in &mut self.limbs {
            if *limb + 1 < WIDE_BASE as u32 {
                *limb += 1;
                return true;
            }
            *limb = 0;
        }
        false
    }

    fn as_u128(self) -> Option<u128> {
        (!self.limbs[4..].iter().any(|&limb| limb != 0)).then(|| {
            self.limbs[..4].iter().rev().fold(0_u128, |value, &limb| {
                value * WIDE_BASE as u128 + u128::from(limb)
            })
        })
    }
}

impl PartialEq for WideMagnitude {
    fn eq(&self, other: &Self) -> bool {
        self.limbs == other.limbs
    }
}

impl Eq for WideMagnitude {}

impl PartialOrd for WideMagnitude {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WideMagnitude {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.limbs.iter().rev().cmp(other.limbs.iter().rev())
    }
}

fn fit_wide_decimal(product: WideMagnitude, scale: u32, negative: bool) -> Option<DecimalValue> {
    for target_scale in (0..=scale.min(28)).rev() {
        let (mut coefficient, round_up) = product.divide_power10(scale - target_scale);
        if round_up && !coefficient.add_one() {
            continue;
        }
        let Some(magnitude) = coefficient.as_u128() else {
            continue;
        };
        if magnitude > MAX_DECIMAL_COEFFICIENT as u128 {
            continue;
        }
        let coefficient = i128::try_from(magnitude).ok()?;
        let coefficient = if negative {
            coefficient.checked_neg()?
        } else {
            coefficient
        };
        return DecimalValue::new(coefficient, target_scale);
    }
    None
}

fn round_scale(value: i128, exponent: u32) -> Option<i128> {
    if exponent == 0 {
        return Some(value);
    }
    if exponent >= 39 {
        return Some(0);
    }
    round_divide(value, pow10(exponent)?)
}

fn parse_single(value: &str) -> Option<f32> {
    match value.trim() {
        "INF" | "Infinity" => Some(f32::INFINITY),
        "-INF" | "-Infinity" => Some(f32::NEG_INFINITY),
        "NaN" => Some(f32::NAN),
        value => value.parse().ok(),
    }
}

fn parse_float(value: &str) -> Option<f64> {
    match value.trim() {
        "INF" | "Infinity" => Some(f64::INFINITY),
        "-INF" | "-Infinity" => Some(f64::NEG_INFINITY),
        "NaN" => Some(f64::NAN),
        value => value.parse().ok(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct DateTimeValue {
    ticks: i64,
    kind: DateTimeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fold: Option<DateTimeFold>,
}

impl<'de> Deserialize<'de> for DateTimeValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            ticks: i64,
            kind: DateTimeKind,
            #[serde(default)]
            fold: Option<DateTimeFold>,
        }

        let Wire { ticks, kind, fold } = Wire::deserialize(deserializer)?;
        let value = Self::new(ticks, kind)
            .ok_or_else(|| D::Error::custom("DateTime ticks are out of range"))?;
        Ok(Self { fold, ..value })
    }
}

impl DateTimeValue {
    pub fn parse(source: &str) -> Option<Self> {
        let (ticks, _, _) = parse_datetime_parts(source, true, FractionRounding::AwayFromZero)?;
        Self::new(ticks, DateTimeKind::Unspecified)
    }

    pub fn parse_with_timezone(source: &str, timezone: &str) -> Option<Self> {
        let (ticks, offset, _) =
            parse_datetime_parts(source, true, FractionRounding::AwayFromZero)?;
        let Some(offset) = offset else {
            return Self::new(ticks, DateTimeKind::Unspecified);
        };
        let zone = data_table_timezone(timezone).ok()?;
        let instant = timestamp_from_ticks(ticks.checked_sub(i64::from(offset) * 10_000_000)?)?;
        let civil = zone.to_datetime(instant);
        let value = Self::new(local_ticks_at(&zone, instant)?, DateTimeKind::Local)?;
        Some(Self {
            fold: fold_for_timestamp(&zone, civil, instant),
            ..value
        })
    }

    pub fn parse_xml(source: &str, mode: DateTimeMode, timezone: &str) -> Option<Self> {
        let zone = data_table_timezone(timezone).ok()?;
        Self::parse_xml_in_timezone(source, mode, &zone)
    }

    pub(crate) fn parse_xml_in_timezone(
        source: &str,
        mode: DateTimeMode,
        zone: &TimeZone,
    ) -> Option<Self> {
        let (wall_ticks, offset, zulu) =
            parse_datetime_parts(source, false, FractionRounding::ToEven)?;
        match mode {
            DateTimeMode::Utc => {
                let ticks = wall_ticks.checked_sub(i64::from(offset.unwrap_or(0)) * 10_000_000)?;
                Self::new(ticks, DateTimeKind::Utc)
            }
            DateTimeMode::Unspecified | DateTimeMode::UnspecifiedLocal => {
                let ticks = if zulu {
                    wall_ticks
                } else if let Some(offset) = offset {
                    let instant = timestamp_from_ticks(
                        wall_ticks.checked_sub(i64::from(offset) * 10_000_000)?,
                    )?;
                    local_ticks_at(zone, instant)?
                } else {
                    wall_ticks
                };
                Self::new(ticks, DateTimeKind::Unspecified)
            }
            DateTimeMode::Local => {
                let civil = ticks_to_civil(wall_ticks)?;
                let timestamp = match offset {
                    Some(offset) => timestamp_from_ticks(
                        wall_ticks.checked_sub(i64::from(offset) * 10_000_000)?,
                    )?,
                    None => timestamp_for_civil(zone, civil, None)?,
                };
                let local = zone.to_datetime(timestamp);
                let ticks = if offset.is_some() {
                    local_ticks_at(zone, timestamp)?
                } else {
                    wall_ticks
                };
                let fold = offset
                    .and_then(|_| fold_for_timestamp(zone, local, timestamp))
                    .filter(|_| {
                        !uses_negative_dst(zone, local)
                            || timestamp_for_civil(zone, local, None) == Some(timestamp)
                    });
                let value = Self::new(ticks, DateTimeKind::Local)?;
                Some(Self { fold, ..value })
            }
        }
    }

    pub fn to_xml(self, mode: DateTimeMode, timezone: &str) -> Option<String> {
        let zone = match mode {
            DateTimeMode::Local | DateTimeMode::UnspecifiedLocal => {
                Some(data_table_timezone(timezone).ok()?)
            }
            DateTimeMode::Unspecified | DateTimeMode::Utc => None,
        };
        self.to_xml_with_zone(mode, zone.as_ref())
    }

    pub(crate) fn to_xml_in_timezone(self, mode: DateTimeMode, zone: &TimeZone) -> Option<String> {
        self.to_xml_with_zone(mode, Some(zone))
    }

    fn to_xml_with_zone(self, mode: DateTimeMode, timezone: Option<&TimeZone>) -> Option<String> {
        let civil = ticks_to_civil(self.ticks)?;
        let mut result = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            civil.year(),
            civil.month(),
            civil.day(),
            civil.hour(),
            civil.minute(),
            civil.second(),
        );
        let fraction = u32::try_from(civil.subsec_nanosecond()).ok()? / 100;
        if fraction != 0 {
            let mut digits = format!("{fraction:07}");
            while digits.ends_with('0') {
                digits.pop();
            }
            result.push('.');
            result.push_str(&digits);
        }
        match mode {
            DateTimeMode::Utc => result.push('Z'),
            DateTimeMode::Local | DateTimeMode::UnspecifiedLocal => {
                let zone = timezone?;
                let timestamp = timestamp_for_civil(zone, civil, self.fold)?;
                let seconds = normalized_offset(zone, timestamp)?;
                let sign = if seconds < 0 { '-' } else { '+' };
                let minutes = seconds.unsigned_abs() / 60;
                write!(result, "{sign}{:02}:{:02}", minutes / 60, minutes % 60).ok()?;
            }
            DateTimeMode::Unspecified => {}
        }
        Some(result)
    }

    pub fn convert_mode(self, mode: DateTimeMode, timezone: &str) -> Option<Self> {
        let target_kind = match mode {
            DateTimeMode::Local => DateTimeKind::Local,
            DateTimeMode::Unspecified | DateTimeMode::UnspecifiedLocal => DateTimeKind::Unspecified,
            DateTimeMode::Utc => DateTimeKind::Utc,
        };
        if self.kind == target_kind {
            return Some(Self {
                fold: if target_kind == DateTimeKind::Local {
                    self.fold
                } else {
                    None
                },
                ..self
            });
        }
        if target_kind == DateTimeKind::Unspecified {
            return Self::new(self.ticks, target_kind);
        }
        let zone = data_table_timezone(timezone).ok()?;
        let instant = match self.kind {
            DateTimeKind::Utc => timestamp_from_ticks(self.ticks)?,
            DateTimeKind::Local | DateTimeKind::Unspecified => {
                let civil = ticks_to_civil(self.ticks)?;
                let timestamp = timestamp_for_civil(&zone, civil, self.fold)?;
                let seconds = normalized_offset(&zone, timestamp)?;
                timestamp_from_ticks(self.ticks.checked_sub(i64::from(seconds) * 10_000_000)?)?
            }
        };
        if target_kind == DateTimeKind::Utc {
            let ticks = ticks_from_timestamp(instant)?;
            Self::new(ticks, DateTimeKind::Utc)
        } else {
            let civil = zone.to_datetime(instant);
            let ticks = local_ticks_at(&zone, instant)?;
            let fold = fold_for_timestamp(&zone, civil, instant);
            Some(Self {
                ticks,
                kind: DateTimeKind::Local,
                fold,
            })
        }
    }

    pub fn new(ticks: i64, kind: DateTimeKind) -> Option<Self> {
        (0..=3_155_378_975_999_999_999)
            .contains(&ticks)
            .then_some(Self {
                ticks,
                kind,
                fold: None,
            })
    }

    pub fn ticks(self) -> i64 {
        self.ticks
    }

    pub fn kind(self) -> DateTimeKind {
        self.kind
    }

    pub fn fold(self) -> Option<DateTimeFold> {
        self.fold
    }

    pub fn to_dotnet_string(self) -> Option<String> {
        let civil = ticks_to_civil(self.ticks)?;
        Some(format!(
            "{:02}/{:02}/{:04} {:02}:{:02}:{:02}",
            civil.month(),
            civil.day(),
            civil.year(),
            civil.hour(),
            civil.minute(),
            civil.second(),
        ))
    }
}

#[derive(Clone, Copy)]
enum FractionRounding {
    AwayFromZero,
    ToEven,
}

fn parse_datetime_parts(
    source: &str,
    allow_date_only: bool,
    rounding: FractionRounding,
) -> Option<(i64, Option<i32>, bool)> {
    let source = source.trim();
    let (body, offset, zulu) = if let Some(body) = source.strip_suffix(['Z', 'z']) {
        (body, Some(0), true)
    } else {
        let offset_position = source
            .char_indices()
            .skip(10)
            .find_map(|(index, byte)| matches!(byte, '+' | '-').then_some(index));
        match offset_position {
            Some(index) => {
                let (body, raw_offset) = source.split_at(index);
                let sign = if raw_offset.starts_with('-') { -1 } else { 1 };
                let raw_offset = &raw_offset[1..];
                let (hours, minutes) = raw_offset.split_once(':')?;
                if hours.len() != 2
                    || minutes.len() != 2
                    || !hours.bytes().all(|byte| byte.is_ascii_digit())
                    || !minutes.bytes().all(|byte| byte.is_ascii_digit())
                {
                    return None;
                }
                let hours = hours.parse::<i32>().ok()?;
                let minutes = minutes.parse::<i32>().ok()?;
                if hours > 14 || minutes > 59 || hours == 14 && minutes != 0 {
                    return None;
                }
                (body, Some(sign * (hours * 60 + minutes) * 60), false)
            }
            None => (source, None, false),
        }
    };
    let (date, time) = match body.split_once('T') {
        Some(parts) => parts,
        None if allow_date_only => body.split_once(' ').unwrap_or((body, "00:00:00")),
        None => return None,
    };
    let slash = allow_date_only && date.contains('/');
    let mut date = date.split(if slash { '/' } else { '-' });
    let first = date.next()?;
    let second = date.next()?;
    let third = date.next()?;
    let (year, month, day) = if slash {
        (third, first, second)
    } else {
        (first, second, third)
    };
    if !allow_date_only
        && (year.len() != 4
            || month.len() != 2
            || day.len() != 2
            || !year.bytes().all(|byte| byte.is_ascii_digit())
            || !month.bytes().all(|byte| byte.is_ascii_digit())
            || !day.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return None;
    }
    let year = year.parse::<i32>().ok()?;
    let year = if slash
        && third.len() <= 2
        && third.bytes().all(|byte| byte.is_ascii_digit())
        && (0..=99).contains(&year)
    {
        if year <= 49 { 2000 + year } else { 1900 + year }
    } else {
        year
    };
    let month = month.parse::<u32>().ok()?;
    let day = day.parse::<u32>().ok()?;
    if date.next().is_some() || !valid_date(year, month, day) {
        return None;
    }
    let (clock, fraction) = match time.split_once('.') {
        Some((_, "")) if !allow_date_only => return None,
        Some(parts) => parts,
        None => (time, ""),
    };
    let mut clock = clock.split(':');
    let hour = clock.next()?;
    let minute = clock.next()?;
    let second = clock.next()?;
    if !allow_date_only && (hour.len() != 2 || minute.len() != 2 || second.len() != 2) {
        return None;
    }
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    let second = second.parse::<u32>().ok()?;
    if clock.next().is_some()
        || hour > 23
        || minute > 59
        || second > 59
        || !fraction.bytes().all(|value| value.is_ascii_digit())
    {
        return None;
    }
    let mut fraction_digits = fraction.bytes();
    let mut fraction = 0_i64;
    for _ in 0..7 {
        fraction = fraction.checked_mul(10)?.checked_add(i64::from(
            fraction_digits.next().map_or(0, |digit| digit - b'0'),
        ))?;
    }
    let round_digit = fraction_digits.next().map(|digit| digit - b'0');
    let round_up = round_digit.is_some_and(|digit| {
        digit > 5
            || (digit == 5
                && (fraction_digits.any(|digit| digit != b'0')
                    || matches!(rounding, FractionRounding::AwayFromZero)
                    || fraction % 2 != 0))
    });
    if round_up {
        fraction += 1;
    }
    let days = days_from_civil(year, month, day);
    let ticks = days.checked_mul(864_000_000_000)?.checked_add(
        i64::from(hour * 3600 + minute * 60 + second)
            .checked_mul(10_000_000)?
            .checked_add(fraction)?,
    )?;
    Some((ticks, offset, zulu))
}

const DOTNET_UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
const MARCH_EPOCH_TO_DOTNET_EPOCH_DAYS: i64 = 306;

fn ticks_to_civil(ticks: i64) -> Option<civil::DateTime> {
    let days = i32::try_from(ticks.div_euclid(864_000_000_000)).ok()?;
    let remainder = ticks.rem_euclid(864_000_000_000);
    let (year, month, day) = civil_from_days(i64::from(days));
    Some(civil::date(i16::try_from(year).ok()?, month, day).at(
        (remainder / 36_000_000_000) as i8,
        ((remainder / 600_000_000) % 60) as i8,
        ((remainder / 10_000_000) % 60) as i8,
        ((remainder % 10_000_000) * 100) as i32,
    ))
}

fn civil_from_days(days_since_year_one: i64) -> (i32, i8, i8) {
    let z = days_since_year_one + MARCH_EPOCH_TO_DOTNET_EPOCH_DAYS;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (
        i32::try_from(year + i64::from(month <= 2)).unwrap(),
        month as i8,
        day as i8,
    )
}

fn timestamp_from_ticks(ticks: i64) -> Option<Timestamp> {
    let unix_ticks = ticks.checked_sub(DOTNET_UNIX_EPOCH_TICKS)?;
    Timestamp::new(
        unix_ticks.div_euclid(10_000_000),
        (unix_ticks.rem_euclid(10_000_000) * 100) as i32,
    )
    .ok()
}

fn ticks_from_timestamp(timestamp: Timestamp) -> Option<i64> {
    if timestamp.as_nanosecond() % 100 != 0 {
        return None;
    }
    i64::try_from(timestamp.as_nanosecond().div_euclid(100))
        .ok()?
        .checked_add(DOTNET_UNIX_EPOCH_TICKS)
}

fn normalized_offset(zone: &TimeZone, timestamp: Timestamp) -> Option<i32> {
    let seconds = zone.to_offset_info(timestamp).offset().seconds();
    if seconds % 60 == 0 {
        return (seconds.unsigned_abs() <= 14 * 3600).then_some(seconds);
    }
    let base = standard_offset(zone) / 60 * 60;
    let normalized = base + (seconds - base) / 60 * 60;
    (normalized.unsigned_abs() <= 14 * 3600).then_some(normalized)
}

fn standard_offset(zone: &TimeZone) -> i32 {
    let now = Timestamp::now();
    let mut samples = [0, -183, 183, -366, 366, -549, 549, -732, 732]
        .into_iter()
        .filter_map(|days| Timestamp::new(now.as_second() + days * 86_400, 0).ok())
        .map(|sample| zone.to_offset_info(sample));
    // Jiff's Dublin data marks winter GMT as standard, while .NET uses summer IST.
    if matches!(zone.iana_name(), Some("Europe/Dublin" | "Eire")) {
        samples.max_by_key(|info| info.offset().seconds())
    } else {
        samples.find(|info| info.dst() == Dst::No)
    }
    .unwrap_or_else(|| zone.to_offset_info(now))
    .offset()
    .seconds()
}

fn local_ticks_at(zone: &TimeZone, timestamp: Timestamp) -> Option<i64> {
    let seconds = normalized_offset(zone, timestamp)?;
    ticks_from_timestamp(timestamp)?.checked_add(i64::from(seconds) * 10_000_000)
}

fn uses_negative_dst(zone: &TimeZone, value: civil::DateTime) -> bool {
    // The bundled tzdb uses rearguard DST flags for these negative-DST rules.
    match zone.iana_name() {
        Some("Europe/Dublin" | "Eire") => true,
        Some("Africa/Casablanca" | "Africa/El_Aaiun") => value.date() >= civil::date(2018, 10, 28),
        Some("Africa/Windhoek") => {
            (civil::date(1994, 3, 20)..civil::date(2017, 9, 4)).contains(&value.date())
        }
        _ => false,
    }
}

fn timestamp_for_civil(
    zone: &TimeZone,
    value: civil::DateTime,
    fold: Option<DateTimeFold>,
) -> Option<Timestamp> {
    let candidates = zone.to_ambiguous_timestamp(value);
    match fold {
        Some(DateTimeFold::Daylight) | Some(DateTimeFold::Standard) => {
            let earlier = candidates.earlier().ok()?;
            let later = candidates.later().ok()?;
            if earlier == later
                || zone.to_datetime(earlier) != value
                || zone.to_datetime(later) != value
            {
                return None;
            }
            let want_daylight = fold == Some(DateTimeFold::Daylight);
            [earlier, later].into_iter().find(|timestamp| {
                (zone.to_offset_info(*timestamp).dst() == Dst::Yes) == want_daylight
            })
        }
        None => {
            let earlier = candidates.earlier().ok()?;
            let later = candidates.later().ok()?;
            if earlier == later {
                Some(earlier)
            } else if uses_negative_dst(zone, value) {
                [earlier, later]
                    .into_iter()
                    .max_by_key(|timestamp| zone.to_offset_info(*timestamp).offset().seconds())
            } else if matches!(candidates.offset(), AmbiguousOffset::Gap { .. })
                && zone.to_offset_info(earlier).dst() == zone.to_offset_info(later).dst()
            {
                Some(later)
            } else {
                [earlier, later]
                    .into_iter()
                    .find(|timestamp| zone.to_offset_info(*timestamp).dst() == Dst::No)
                    .or_else(|| candidates.compatible().ok())
            }
        }
    }
}

fn fold_for_timestamp(
    zone: &TimeZone,
    value: civil::DateTime,
    timestamp: Timestamp,
) -> Option<DateTimeFold> {
    if zone.to_datetime(timestamp) != value {
        return None;
    }
    let AmbiguousOffset::Fold { before, after } = zone.to_ambiguous_timestamp(value).offset()
    else {
        return None;
    };
    let offset = zone.to_offset_info(timestamp).offset();
    if offset != before && offset != after {
        return None;
    }
    Some(if zone.to_offset_info(timestamp).dst() == Dst::Yes {
        DateTimeFold::Daylight
    } else {
        DateTimeFold::Standard
    })
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    if !(1..=9999).contains(&year) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    day > 0 && day <= days
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i32::try_from(month).expect("month is bounded");
    let day = i32::try_from(day).expect("day is bounded");
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era) - MARCH_EPOCH_TO_DOTNET_EPOCH_DAYS
}

#[cfg(test)]
mod tests {
    use super::{
        DataKind, DataRow, DataTable, DataTableError, DataTables, DataValue, DateTimeKind,
        DateTimeValue, DecimalValue, UniqueConstraint, data_values_equal, unique_value,
    };
    use brera_core::EraString;

    #[test]
    fn decimal_division_uses_adaptive_precision_and_round_to_even() {
        let divide = |left: &str, right: &str| {
            DecimalValue::parse(left)
                .unwrap()
                .checked_div(DecimalValue::parse(right).unwrap())
                .unwrap()
                .to_string()
        };
        assert_eq!(divide("8", "1"), "8");
        assert_eq!(divide("8.00", "1.0"), "8.0");
        assert_eq!(divide("2", "3"), "0.6666666666666666666666666667");
        assert_eq!(divide("1.00", "8"), "0.125");
        assert_eq!(divide("1", "40"), "0.025");
    }

    #[test]
    fn decimal_parse_rounds_to_dotnet_precision() {
        assert_eq!(
            DecimalValue::parse("0.12345678901234567890123456789")
                .unwrap()
                .to_string(),
            "0.1234567890123456789012345679"
        );
        assert_eq!(
            DecimalValue::parse("1.00000000000000000000000000005")
                .unwrap()
                .to_string(),
            "1.0000000000000000000000000000"
        );
        assert_eq!(
            DecimalValue::parse("1.00000000000000000000000000015")
                .unwrap()
                .to_string(),
            "1.0000000000000000000000000002"
        );
        assert_eq!(
            DecimalValue::parse("0.00000000000000000000000000001")
                .unwrap()
                .to_string(),
            "0.0000000000000000000000000000"
        );
        assert_eq!(
            DecimalValue::parse("12345678901234567890123456789.1")
                .unwrap()
                .to_string(),
            "12345678901234567890123456789"
        );
        assert_eq!(
            DecimalValue::parse("79228162514264337593543950334.6")
                .unwrap()
                .to_string(),
            "79228162514264337593543950335"
        );
        assert_eq!(
            DecimalValue::parse("79228162514264337593543950334.9")
                .unwrap()
                .to_string(),
            "79228162514264337593543950335"
        );
        assert_eq!(
            DecimalValue::parse("79228162514264337593543950335.1")
                .unwrap()
                .to_string(),
            "79228162514264337593543950335"
        );
        assert!(DecimalValue::parse("79228162514264337593543950335.5").is_none());
        assert!(DecimalValue::parse("79228162514264337593543950335.9").is_none());
        assert!(DecimalValue::parse("79228162514264337593543950336.0").is_none());
        assert!(DecimalValue::parse("-+1").is_none());
        assert!(DecimalValue::parse("+-1").is_none());
    }

    #[test]
    fn decimal_addition_aligns_without_i128_overflow() {
        let left = DecimalValue::parse("-2358443056694107988575.563288").unwrap();
        let right = DecimalValue::parse("-0.0004278695724654334213582415").unwrap();
        assert_eq!(
            left.checked_add(right).unwrap().to_string(),
            "-2358443056694107988575.5637159"
        );
        assert_eq!(
            left.checked_sub(right).unwrap().to_string(),
            "-2358443056694107988575.5628601"
        );

        let left = DecimalValue::parse("345115251.7527183695428").unwrap();
        let right = DecimalValue::parse("-18974860185098634048552814").unwrap();
        assert_eq!(
            left.checked_add(right).unwrap().to_string(),
            "-18974860185098633703437562.247"
        );
        assert_eq!(
            left.checked_sub(right).unwrap().to_string(),
            "18974860185098634393668065.753"
        );
    }

    #[test]
    fn decimal_multiplication_rounds_results_past_scale_limit() {
        assert_eq!(
            DecimalValue::parse("1.20")
                .unwrap()
                .checked_add(DecimalValue::parse("1.30").unwrap())
                .unwrap()
                .to_string(),
            "2.50"
        );
        assert_eq!(
            DecimalValue::parse("1.20")
                .unwrap()
                .checked_mul(DecimalValue::parse("1.30").unwrap())
                .unwrap()
                .to_string(),
            "1.5600"
        );
        let value = DecimalValue::parse("0.0000000000000000000000000001")
            .unwrap()
            .checked_mul(DecimalValue::parse("0.5").unwrap())
            .unwrap();
        assert_eq!(value.to_string(), "0.0000000000000000000000000000");
        assert_eq!(value.scale, 28);

        let value = DecimalValue::parse("0.0000000000000000000000000003")
            .unwrap()
            .checked_mul(DecimalValue::parse("0.17").unwrap())
            .unwrap();
        assert_eq!(value.to_string(), "0.0000000000000000000000000001");

        let value = DecimalValue::parse("79228162514264337593543950335")
            .unwrap()
            .checked_mul(DecimalValue::parse("0.2").unwrap())
            .unwrap();
        assert_eq!(value.to_string(), "15845632502852867518708790067");

        let value = DecimalValue::parse("1000000000.000000001")
            .unwrap()
            .checked_mul(DecimalValue::parse("1000000.000051").unwrap())
            .unwrap();
        assert_eq!(value.to_string(), "1000000000051000.0010000000001");

        let value = DecimalValue::parse("1072.8517548185826334241253949")
            .unwrap()
            .checked_mul(DecimalValue::parse("5996.7937918600562382383363621").unwrap())
            .unwrap();
        assert_eq!(value.to_string(), "6433670.7428822435119748923743");
    }

    #[test]
    fn parses_datetime_fraction_past_ticks_with_dotnet_rounding() {
        let base = DateTimeValue::parse("2024-03-02T00:00:00").unwrap();
        assert_eq!(
            DateTimeValue::parse("2024-03-02T00:00:00.00000005")
                .unwrap()
                .ticks(),
            base.ticks() + 1
        );
        assert_eq!(
            DateTimeValue::parse("2024-03-02T00:00:00.00000015")
                .unwrap()
                .ticks(),
            base.ticks() + 2
        );
        assert_eq!(
            DateTimeValue::parse("2024-03-02T00:00:00.99999995")
                .unwrap()
                .ticks(),
            base.ticks() + 10_000_000
        );
        assert_eq!(
            DateTimeValue::parse_xml(
                "2024-03-02T00:00:00.00000005",
                super::DateTimeMode::Unspecified,
                "Etc/UTC",
            )
            .unwrap()
            .ticks(),
            base.ticks()
        );
        assert!(
            DateTimeValue::parse_with_timezone("9999-12-31T23:59:59.99999995+00:00", "Etc/UTC",)
                .is_none()
        );
    }

    #[test]
    fn historical_datetime_offsets_use_the_standard_offset_as_the_rounding_base() {
        for (zone, offset) in [
            ("Asia/Seoul", "+08:28"),
            ("Asia/Shanghai", "+08:05"),
            ("America/New_York", "-04:57"),
            ("Africa/Monrovia", "-00:43"),
            ("Europe/Dublin", "-00:25"),
        ] {
            let value = DateTimeValue::parse_xml(
                "1880-03-01T13:02:03",
                super::DateTimeMode::UnspecifiedLocal,
                zone,
            )
            .unwrap();
            let output = value
                .to_xml(super::DateTimeMode::UnspecifiedLocal, zone)
                .unwrap();
            assert_eq!(output, format!("1880-03-01T13:02:03{offset}"));
            assert_eq!(
                DateTimeValue::parse_xml(&output, super::DateTimeMode::UnspecifiedLocal, zone)
                    .unwrap(),
                value
            );
            let local = value
                .convert_mode(super::DateTimeMode::Local, zone)
                .unwrap();
            let utc = local.convert_mode(super::DateTimeMode::Utc, zone).unwrap();
            assert_eq!(
                utc.convert_mode(super::DateTimeMode::Local, zone).unwrap(),
                local
            );
        }
        for source in [
            "2024-01-15T13:02:03-05:00",
            "2024-07-15T13:02:03-04:00",
            "2024-11-03T01:30:00-04:00",
            "2024-11-03T01:30:00-05:00",
        ] {
            let value =
                DateTimeValue::parse_xml(source, super::DateTimeMode::Local, "America/New_York")
                    .unwrap();
            assert_eq!(
                value.to_xml(super::DateTimeMode::Local, "America/New_York"),
                Some(source.into())
            );
        }
    }

    #[test]
    fn dublin_historical_summer_uses_reference_base_offset() {
        for zone in ["Europe/Dublin", "Eire"] {
            let value = DateTimeValue::parse_xml(
                "1916-07-01T13:02:03",
                super::DateTimeMode::UnspecifiedLocal,
                zone,
            )
            .unwrap();
            let output = value
                .to_xml(super::DateTimeMode::UnspecifiedLocal, zone)
                .unwrap();
            assert_eq!(output, "1916-07-01T13:02:03+00:35");
            assert_eq!(
                DateTimeValue::parse_xml(&output, super::DateTimeMode::UnspecifiedLocal, zone)
                    .unwrap(),
                value
            );
        }
    }

    #[test]
    fn local_xml_datetime_preserves_spring_gap_wall_time() {
        for (source, offset) in [
            ("2024-03-10T01:30:00", "-05:00"),
            ("2024-03-10T02:30:00", "-05:00"),
            ("2024-03-10T03:30:00", "-04:00"),
            ("2024-11-03T01:30:00", "-05:00"),
        ] {
            let value =
                DateTimeValue::parse_xml(source, super::DateTimeMode::Local, "America/New_York")
                    .unwrap();
            assert_eq!(
                value.to_xml(super::DateTimeMode::Local, "America/New_York"),
                Some(format!("{source}{offset}"))
            );
        }
    }

    #[test]
    fn local_xml_datetime_handles_negative_dst_transitions() {
        for (zone, source, expected) in [
            (
                "Europe/Dublin",
                "2024-10-27T01:30:00",
                "2024-10-27T01:30:00+01:00",
            ),
            (
                "Eire",
                "2024-10-27T01:30:00+00:00",
                "2024-10-27T01:30:00+01:00",
            ),
            (
                "Europe/Dublin",
                "2024-10-27T01:30:00+01:00",
                "2024-10-27T01:30:00+01:00",
            ),
            (
                "Europe/Dublin",
                "2024-10-27T01:30:00Z",
                "2024-10-27T01:30:00+01:00",
            ),
            (
                "Europe/Dublin",
                "2024-03-31T01:30:00",
                "2024-03-31T01:30:00+01:00",
            ),
            (
                "Europe/Dublin",
                "1967-10-29T02:30:00",
                "1967-10-29T02:30:00+01:00",
            ),
            (
                "Europe/Dublin",
                "1916-10-01T02:30:00",
                "1916-10-01T02:30:00+00:35",
            ),
            (
                "Africa/Casablanca",
                "2024-03-10T02:30:00",
                "2024-03-10T02:30:00+01:00",
            ),
            (
                "Africa/Casablanca",
                "2024-03-10T02:30:00+00:00",
                "2024-03-10T02:30:00+01:00",
            ),
            (
                "Africa/Casablanca",
                "2024-04-14T02:30:00",
                "2024-04-14T02:30:00+01:00",
            ),
            (
                "Africa/Casablanca",
                "2017-05-21T02:30:00",
                "2017-05-21T02:30:00+00:00",
            ),
            (
                "Africa/Casablanca",
                "2018-05-13T02:30:00",
                "2018-05-13T02:30:00+00:00",
            ),
            (
                "Africa/Casablanca",
                "2019-05-05T02:30:00",
                "2019-05-05T02:30:00+01:00",
            ),
            (
                "Africa/El_Aaiun",
                "2024-03-10T02:30:00",
                "2024-03-10T02:30:00+01:00",
            ),
            (
                "Africa/Windhoek",
                "1994-03-20T23:30:00",
                "1994-03-20T23:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2016-04-03T00:30:00",
                "2016-04-03T00:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2016-04-03T01:30:00",
                "2016-04-03T01:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2016-04-03T01:30:00+01:00",
                "2016-04-03T01:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2016-04-03T01:30:00+02:00",
                "2016-04-03T01:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2016-04-03T02:30:00",
                "2016-04-03T02:30:00+01:00",
            ),
            (
                "Africa/Windhoek",
                "2016-09-04T02:30:00",
                "2016-09-04T02:30:00+02:00",
            ),
            (
                "Africa/Windhoek",
                "2017-09-03T02:30:00",
                "2017-09-03T02:30:00+02:00",
            ),
            (
                "Europe/London",
                "2024-10-27T01:30:00",
                "2024-10-27T01:30:00+00:00",
            ),
            (
                "Australia/Lord_Howe",
                "2024-04-07T01:45:00",
                "2024-04-07T01:45:00+10:30",
            ),
            (
                "Europe/Prague",
                "1946-12-01T02:30:00",
                "1946-12-01T02:30:00+01:00",
            ),
            (
                "Europe/Prague",
                "1946-12-01T02:30:00+00:00",
                "1946-12-01T02:30:00+01:00",
            ),
            (
                "Europe/Prague",
                "1947-02-23T02:30:00",
                "1947-02-23T02:30:00+01:00",
            ),
            (
                "Europe/Moscow",
                "2014-10-26T01:30:00",
                "2014-10-26T01:30:00+04:00",
            ),
            (
                "Asia/Kathmandu",
                "1986-01-01T00:05:00",
                "1986-01-01T00:05:00+05:45",
            ),
            (
                "Pacific/Apia",
                "2011-12-30T12:00:00",
                "2011-12-30T12:00:00+14:00",
            ),
            (
                "Pacific/Kwajalein",
                "1993-08-21T12:00:00",
                "1993-08-21T12:00:00+12:00",
            ),
        ] {
            let value = DateTimeValue::parse_xml(source, super::DateTimeMode::Local, zone).unwrap();
            assert_eq!(
                value.to_xml(super::DateTimeMode::Local, zone).as_deref(),
                Some(expected),
                "{zone} {source}"
            );
            if source.len() == 19 {
                let unspecified =
                    DateTimeValue::parse_xml(source, super::DateTimeMode::UnspecifiedLocal, zone)
                        .unwrap();
                assert_eq!(
                    unspecified
                        .to_xml(super::DateTimeMode::UnspecifiedLocal, zone)
                        .as_deref(),
                    Some(expected),
                    "unspecified {zone} {source}"
                );
            }
        }

        let value = DateTimeValue::parse_xml(
            "2024-10-27T01:30:00",
            super::DateTimeMode::Local,
            "Europe/Dublin",
        )
        .unwrap();
        let stored = DateTimeValue {
            fold: Some(super::DateTimeFold::Standard),
            ..value
        };
        assert_eq!(
            stored
                .to_xml(super::DateTimeMode::Local, "Europe/Dublin")
                .as_deref(),
            Some("2024-10-27T01:30:00+00:00")
        );

        let value = DateTimeValue::parse_xml(
            "2016-04-03T01:30:00",
            super::DateTimeMode::Local,
            "Africa/Windhoek",
        )
        .unwrap();
        let stored = DateTimeValue {
            fold: Some(super::DateTimeFold::Standard),
            ..value
        };
        assert_eq!(
            stored
                .to_xml(super::DateTimeMode::Local, "Africa/Windhoek")
                .as_deref(),
            Some("2016-04-03T01:30:00+01:00")
        );
        let zone = jiff::tz::TimeZone::get("Africa/Windhoek").unwrap();
        for (date, expected) in [
            (jiff::civil::date(1994, 3, 19), false),
            (jiff::civil::date(1994, 3, 20), true),
            (jiff::civil::date(2017, 9, 3), true),
            (jiff::civil::date(2017, 9, 4), false),
        ] {
            assert_eq!(
                super::uses_negative_dst(&zone, date.at(12, 0, 0, 0)),
                expected
            );
        }
    }

    #[test]
    fn xml_datetime_rejects_signed_fields_and_empty_fraction() {
        for source in [
            "2024-03-01T13:02:03+00:-1",
            "2024-03-01T13:02:03++1:00",
            "2024-03-01T13:02:03.",
            "2024-+3-01T13:02:03",
            "2024-03-+1T13:02:03",
        ] {
            assert!(
                DateTimeValue::parse_xml(source, super::DateTimeMode::Unspecified, "Etc/UTC")
                    .is_none(),
                "{source}"
            );
        }
        for source in [
            "2024-03-01T13:02:03",
            "2024-03-01T13:02:03.5Z",
            "2024-03-01T13:02:03.5z",
            "2024-03-01T13:02:03+00:01",
        ] {
            assert!(
                DateTimeValue::parse_xml(source, super::DateTimeMode::Unspecified, "Etc/UTC")
                    .is_some(),
                "{source}"
            );
        }
    }

    #[test]
    fn slash_dates_use_dotnet_two_digit_year_window() {
        for (source, expected) in [
            ("03/01/24", "03/01/2024 00:00:00"),
            ("03/01/49", "03/01/2049 00:00:00"),
            ("03/01/50", "03/01/1950 00:00:00"),
            ("03/01/0024", "03/01/0024 00:00:00"),
        ] {
            assert_eq!(
                DateTimeValue::parse(source)
                    .unwrap()
                    .to_dotnet_string()
                    .unwrap(),
                expected
            );
        }
        assert!(
            DateTimeValue::parse_xml(
                "03/01/24T00:00:00",
                super::DateTimeMode::Unspecified,
                "Etc/UTC"
            )
            .is_none()
        );
    }

    #[test]
    fn converts_binary_float_decimal_rounding_and_underflow() {
        for (value, expected) in [
            (-797725.0738990145, "-797725.073899014"),
            (7.753575750511875e-9, "0.00000000775357575051188"),
            (1.0_f64.next_down(), "1.0"),
            (1e-29, "0"),
        ] {
            assert_eq!(
                DecimalValue::from_binary_float(value, false)
                    .unwrap()
                    .to_string(),
                expected
            );
        }
        assert_eq!(
            DecimalValue::from_binary_float(f64::from(1.2345678_f32), true)
                .unwrap()
                .to_string(),
            "1.234568"
        );
    }

    #[test]
    fn creates_the_emuee_id_column() {
        let mut table = DataTable::new();
        assert!(table.case_sensitive);
        assert!(table.rows.is_empty());
        assert_eq!(table.columns.len(), 1);
        assert_eq!(table.columns[0].name, EraString::from("id"));
        assert_eq!(table.columns[0].kind, DataKind::Int64);
        assert!(!table.columns[0].nullable);
        assert_eq!(
            table.constraints,
            [UniqueConstraint {
                columns: vec![0],
                primary_key: true
            }]
        );
        assert_eq!(table.next_id, 1);
        for name in ["ID", "Id", "iD"] {
            assert!(!table.add_column(name.into(), DataKind::String, true));
        }
        assert_eq!(table.columns.len(), 1);
    }

    #[test]
    fn accepts_unique_time_point_ids() {
        let mut table = DataTable::new();
        assert_eq!(table.add_row_nullable_at(42, &[]), Ok(42));
        assert_eq!(table.next_id, 43);
        assert_eq!(
            table.add_row_nullable_at(42, &[]),
            Err(DataTableError::DuplicateId)
        );
        assert_eq!(table.rows.len(), 1);
    }

    #[test]
    fn validated_row_add_preserves_regular_limits_and_uniqueness() {
        let mut normal = DataTable::new();
        assert!(normal.add_column("value".into(), DataKind::Int64, true));
        let mut fast = normal.clone();
        let mut bytes = None;
        for id in [1, 4, 8, 11] {
            assert_eq!(
                fast.add_validated_row_at_era_with_limit_cached(
                    id,
                    &[],
                    super::MAX_DATA_TABLE_BYTES,
                    &mut bytes,
                ),
                normal.add_row_nullable_at_era_with_limit(id, &[], super::MAX_DATA_TABLE_BYTES)
            );
            assert_eq!(bytes, fast.allocation_bytes());
        }
        let pairs = [(
            EraString::from("value"),
            Some(DataValue::String("42".into())),
        )];
        assert_eq!(
            fast.add_validated_row_at_era_with_limit_cached(
                12,
                &pairs,
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes
            ),
            normal.add_row_nullable_at_era_with_limit(12, &pairs, super::MAX_DATA_TABLE_BYTES)
        );
        assert_eq!(fast, normal);
        assert_eq!(
            fast.add_validated_row_at_era_with_limit_cached(
                4,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes
            ),
            Err(DataTableError::DuplicateId)
        );
        assert_eq!(
            fast.add_validated_row_at_era_with_limit_cached(13, &[], 1, &mut bytes),
            Err(DataTableError::Budget)
        );
        assert_eq!(fast, normal);
        for _ in 0..2 {
            assert_eq!(
                fast.add_validated_row_at_era_with_limit_cached(
                    i64::MAX,
                    &[],
                    super::MAX_DATA_TABLE_BYTES,
                    &mut bytes,
                ),
                Err(DataTableError::IdOverflow)
            );
        }
        assert_eq!(fast, normal);
        assert_eq!(bytes, fast.allocation_bytes());

        assert!(fast.add_column("text".into(), DataKind::String, true));
        assert!(normal.add_column("text".into(), DataKind::String, true));
        let value = [("text".into(), DataValue::String("stored text".into()))];
        fast.set_row(1, &value).unwrap();
        normal.set_row(1, &value).unwrap();
        bytes = None;
        assert_eq!(
            fast.add_validated_row_at_era_with_limit_cached(
                13,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes
            ),
            normal.add_row_nullable_at_era_with_limit(13, &[], super::MAX_DATA_TABLE_BYTES)
        );
        assert_eq!(fast, normal);

        let mut constrained = DataTable::new();
        assert!(constrained.add_column("value".into(), DataKind::Int64, true));
        constrained.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        let mut constrained_bytes = None;
        assert_eq!(
            constrained.add_validated_row_at_era_with_limit_cached(
                1,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut constrained_bytes
            ),
            Ok(1)
        );
        assert_eq!(
            constrained.add_validated_row_at_era_with_limit_cached(
                2,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut constrained_bytes
            ),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(constrained_bytes, constrained.allocation_bytes());
    }

    #[test]
    fn cached_row_allocation_tracks_strings_and_failed_appends() {
        let mut table = DataTable::new();
        assert!(table.add_column("text".into(), DataKind::String, true));
        table
            .set_column_default("text", &DataValue::String("default".into()))
            .unwrap();
        let mut bytes = None;
        for (id, values) in [
            (1, vec![]),
            (2, vec![(EraString::from("text"), None)]),
            (
                4,
                vec![(
                    EraString::from("text"),
                    Some(DataValue::String(EraString::from_utf16([0xd800, 42]))),
                )],
            ),
        ] {
            assert_eq!(
                table.add_validated_row_at_era_with_limit_cached(
                    id,
                    &values,
                    super::MAX_DATA_TABLE_BYTES,
                    &mut bytes,
                ),
                Ok(id)
            );
            assert_eq!(bytes, table.allocation_bytes());
        }

        let values = [(EraString::from("text"), Some(DataValue::String("x".into())))];
        let mut expected = table.clone();
        assert_eq!(expected.add_row_nullable_at_era(5, &values), Ok(5));
        let limit = expected.allocation_bytes().unwrap();
        let before = bytes;
        assert_eq!(
            table.add_validated_row_at_era_with_limit_cached(5, &values, limit - 1, &mut bytes),
            Err(DataTableError::Budget)
        );
        assert_eq!(bytes, before);
        assert_eq!(
            table.add_validated_row_at_era_with_limit_cached(5, &values, limit, &mut bytes),
            Ok(5)
        );
        assert_eq!(table, expected);
        assert_eq!(bytes, table.allocation_bytes());
        assert_eq!(
            table.add_validated_row_at_era_with_limit_cached(
                i64::MAX,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
            ),
            Err(DataTableError::IdOverflow)
        );
        assert_eq!(bytes, table.allocation_bytes());

        table.rows[0].values[1] = Some(DataValue::String("direct mutation".into()));
        bytes = None;
        assert_eq!(
            table.add_validated_row_at_era_with_limit_cached(
                6,
                &[],
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
            ),
            Ok(6)
        );
        assert_eq!(bytes, table.allocation_bytes());
    }

    #[test]
    fn column_mutation_tracks_case_mode_and_rows() {
        let mut table = DataTable::new();
        table.rows.push(DataRow { values: vec![None] });
        assert!(table.add_column("Name".into(), DataKind::String, true));
        assert!(!table.add_column("Name".into(), DataKind::Int64, false));
        assert_eq!(table.rows[0].values.len(), 2);
        assert_eq!(table.column_index("name"), Some(1));

        table.case_sensitive = false;
        assert_eq!(table.column_index("name"), Some(1));
        assert!(!table.add_column("NAME".into(), DataKind::String, true));
        assert!(table.remove_column("name"));
        assert_eq!(table.rows[0].values.len(), 1);
        assert!(!table.remove_column("ID"));
    }

    #[test]
    fn protects_id_column_with_case_insensitive_row_writes() {
        let mut table = DataTable::new();
        assert_eq!(table.add_row(&[]), Ok(1));
        assert_eq!(
            table.set_row(1, &[("ID".into(), DataValue::Int(99))]),
            Err(DataTableError::IdColumn)
        );
        assert_eq!(
            table.add_row(&[("iD".into(), DataValue::Int(99))]),
            Err(DataTableError::IdColumn)
        );
        assert_eq!(
            table.set_cell(1, "Id", Some(&DataValue::Int(99)), true),
            Err(DataTableError::IdColumn)
        );
        assert_eq!(table.rows[0].values[0], Some(DataValue::Int(1)));
        assert!(table.validate_snapshot().is_ok());
    }

    #[test]
    fn required_column_addition_with_rows_is_atomic() {
        let mut table = DataTable::new();
        assert_eq!(table.add_row_nullable_at(7, &[]), Ok(7));
        let before = table.clone();
        assert!(before.validate_snapshot().is_ok());
        assert!(!table.add_column("required".into(), DataKind::String, false));
        assert_eq!(table, before);
        assert!(table.validate_snapshot().is_ok());
    }

    #[test]
    fn column_lookup_prefers_exact_then_unique_case_insensitive_match() {
        let mut table = DataTable::new();
        assert!(table.add_column("Name".into(), DataKind::String, true));
        assert_eq!(table.column_index("Name"), Some(1));
        assert_eq!(table.column_index("name"), Some(1));
        table.columns.push(super::DataColumn {
            name: "name".into(),
            kind: DataKind::String,
            nullable: true,
            default: None,
            date_time_mode: super::DateTimeMode::UnspecifiedLocal,
        });
        assert_eq!(table.column_index("name"), Some(2));
        assert_eq!(table.column_index("NAME"), None);
    }

    #[test]
    fn snapshot_column_identity_is_exact_utf16() {
        let mut table = DataTable::new();
        table.case_sensitive = false;
        table.columns.extend([
            super::DataColumn {
                name: "Name".into(),
                kind: DataKind::String,
                nullable: true,
                default: None,
                date_time_mode: super::DateTimeMode::UnspecifiedLocal,
            },
            super::DataColumn {
                name: "name".into(),
                kind: DataKind::String,
                nullable: true,
                default: None,
                date_time_mode: super::DateTimeMode::UnspecifiedLocal,
            },
            super::DataColumn {
                name: "é".into(),
                kind: DataKind::String,
                nullable: true,
                default: None,
                date_time_mode: super::DateTimeMode::UnspecifiedLocal,
            },
            super::DataColumn {
                name: EraString::from_utf16("e\u{301}".encode_utf16()),
                kind: DataKind::String,
                nullable: true,
                default: None,
                date_time_mode: super::DateTimeMode::UnspecifiedLocal,
            },
        ]);
        assert!(table.validate_snapshot().is_ok());

        table.columns.push(super::DataColumn {
            name: "name".into(),
            kind: DataKind::String,
            nullable: true,
            default: None,
            date_time_mode: super::DateTimeMode::UnspecifiedLocal,
        });
        assert_eq!(
            table.validate_snapshot(),
            Err("DataTable column names are not distinct")
        );
    }

    #[test]
    fn maps_emuee_column_types() {
        for (code, name, kind) in [
            (1, "int8", DataKind::Int8),
            (2, "int16", DataKind::Int16),
            (3, "int32", DataKind::Int32),
            (4, "int64", DataKind::Int64),
            (5, "string", DataKind::String),
        ] {
            assert_eq!(DataKind::from_code(code), Some(kind));
            assert_eq!(DataKind::from_name(name), Some(kind));
            assert_eq!(kind.code(), code);
        }
        assert_eq!(DataKind::from_code(0), None);
        assert_eq!(DataKind::from_name("integer"), None);
        for kind in [
            DataKind::Boolean,
            DataKind::Single,
            DataKind::Double,
            DataKind::Decimal,
            DataKind::DateTime,
        ] {
            assert_eq!(kind.code(), i64::MAX);
        }
    }

    #[test]
    fn cached_cell_accounting_preserves_constraints_and_failed_writes() {
        let mut table = DataTable::new();
        assert!(table.add_column("name".into(), DataKind::String, true));
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        table
            .add_row(&[("name".into(), DataValue::String("first".into()))])
            .unwrap();
        table
            .add_row(&[("name".into(), DataValue::String("second".into()))])
            .unwrap();
        let mut bytes = None;
        assert_eq!(
            table.set_cell_at_with_limit_cached(
                0,
                &"name".into(),
                Some(&DataValue::String("longer value".into())),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes
            ),
            Ok(())
        );
        assert_eq!(bytes, table.allocation_bytes());
        let before = table.clone();
        assert_eq!(
            table.set_cell_at_with_limit_cached(
                0,
                &"name".into(),
                Some(&DataValue::String("second".into())),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes
            ),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(table, before);
        assert_eq!(bytes, table.allocation_bytes());
        assert_eq!(
            table.set_cell_at_with_limit_cached(
                0,
                &"name".into(),
                Some(&DataValue::String("a much larger value".into())),
                bytes.unwrap(),
                &mut bytes
            ),
            Err(DataTableError::Budget)
        );
        assert_eq!(table, before);
        assert_eq!(bytes, table.allocation_bytes());
    }

    #[test]
    fn snapshot_column_validation_compares_utf16_across_representations() {
        let mut table = DataTable::new();
        let mut column = table.columns[0].clone();
        column.name = "A".into();
        table.columns.push(column.clone());
        column.name = "a".into();
        table.columns.push(column);
        assert_eq!(table.validate_snapshot(), Ok(()));
        table.columns[2].name = EraString::Utf16(vec![b'A' as u16]);
        assert_eq!(
            table.validate_snapshot(),
            Err("DataTable column names are not distinct")
        );
    }

    #[test]
    fn single_parsing_and_roundtrip_format_use_dotnet_ties() {
        let value = DataKind::Single
            .convert(&DataValue::String("1.0000000596046448".into()))
            .unwrap();
        let DataValue::Single(value) = value else {
            panic!("expected Single")
        };
        assert_eq!(value.get().to_bits(), 0x3f80_0001);
        assert_eq!(super::format_single(2_190_254.25_f64 as f32), "2190254.2");
        assert_eq!(
            super::format_double(f64::from_bits(0x4318_9835_9f45_0019)),
            "1730688878460934.2"
        );
        assert_eq!(super::format_single(-0.0), "-0");
        assert_eq!(super::format_double(f64::INFINITY), "Infinity");
        assert_eq!(super::format_single(f32::NEG_INFINITY), "-Infinity");
        assert_eq!(super::format_double(f64::NAN), "NaN");
    }

    #[test]
    fn adds_updates_and_removes_rows() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.add_column("score".into(), DataKind::Int8, true);
        let id = table
            .add_row(&[
                ("name".into(), DataValue::String("first".into())),
                ("score".into(), DataValue::Int(300)),
            ])
            .unwrap();
        assert_eq!(id, 1);
        assert_eq!(table.next_id, 2);
        assert_eq!(table.rows[0].values[2], Some(DataValue::Int(127)));
        assert_eq!(
            table.set_row(id, &[("name".into(), DataValue::String("updated".into()))]),
            Ok(1)
        );
        assert_eq!(
            table.add_row(&[("id".into(), DataValue::Int(2))]),
            Err(DataTableError::IdColumn)
        );
        assert_eq!(
            table.set_row(99, &[("name".into(), DataValue::String("x".into()))]),
            Err(DataTableError::MissingRow)
        );
        assert_eq!(
            table.set_row(
                id,
                &[
                    ("name".into(), DataValue::String("kept".into())),
                    ("score".into(), DataValue::String("wrong".into())),
                ],
            ),
            Err(DataTableError::Type)
        );
        assert_eq!(
            table.rows[0].values[1],
            Some(DataValue::String("updated".into()))
        );
        assert!(table.remove_row(id));
        assert!(!table.remove_row(id));
    }

    #[test]
    fn accepts_general_datetime_strings_for_row_writes() {
        let mut table = DataTable::new();
        table.add_column("when".into(), DataKind::DateTime, false);
        table
            .add_row(&[("when".into(), DataValue::String("2024-03-02".into()))])
            .unwrap();
        assert_eq!(
            table.rows[0].values[1],
            Some(DataValue::DateTime(
                DateTimeValue::parse("2024-03-02").unwrap()
            ))
        );
        table.columns[1].date_time_mode = super::DateTimeMode::Utc;
        table
            .set_row(
                1,
                &[("when".into(), DataValue::String("2024-03-03".into()))],
            )
            .unwrap();
        let Some(DataValue::DateTime(value)) = table.rows[0].values[1].as_ref() else {
            panic!("expected a dateTime value")
        };
        assert_eq!(value.kind(), DateTimeKind::Utc);
        assert_eq!(
            value.to_dotnet_string().as_deref(),
            Some("03/03/2024 00:00:00")
        );
    }

    #[test]
    fn column_defaults_are_typed_and_clamped() {
        let mut table = DataTable::new();
        table.add_column("score".into(), DataKind::Int8, false);
        assert_eq!(
            table.set_column_default("score", &DataValue::Int(300)),
            Ok(())
        );
        assert_eq!(
            table.set_column_default("score", &DataValue::String("x".into())),
            Err(DataTableError::Type)
        );
        assert_eq!(
            table.set_column_default("missing", &DataValue::Int(1)),
            Err(DataTableError::MissingColumn)
        );
        table.add_row(&[]).unwrap();
        assert_eq!(table.rows[0].values[1], Some(DataValue::Int(127)));
    }

    #[test]
    fn reads_and_writes_cells_by_index_and_id() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        let id = table
            .add_row(&[("name".into(), DataValue::String("first".into()))])
            .unwrap();
        assert_eq!(
            table.cell(0, "name", false),
            Some(&Some(DataValue::String("first".into())))
        );
        assert_eq!(
            table.set_cell(id, "name", Some(&DataValue::String("updated".into())), true),
            Ok(())
        );
        assert_eq!(
            table.cell(id, "name", true),
            Some(&Some(DataValue::String("updated".into())))
        );
        assert_eq!(table.set_cell(id, "name", None, true), Ok(()));
        assert_eq!(table.cell(id, "name", true), Some(&None));
        assert_eq!(
            table.set_cell(id, "id", Some(&DataValue::Int(9)), true),
            Err(DataTableError::IdColumn)
        );
    }

    #[test]
    fn unique_constraints_reject_duplicate_values_including_null() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        assert_eq!(
            table.add_row(&[("name".into(), DataValue::String("first".into()))]),
            Ok(1)
        );
        assert_eq!(
            table.add_row(&[("name".into(), DataValue::String("first".into()))]),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(table.add_row(&[]), Ok(2));
        assert_eq!(table.add_row(&[]), Err(DataTableError::DuplicateValue));

        let mut insensitive = DataTable::new();
        insensitive.case_sensitive = false;
        insensitive.add_column("name".into(), DataKind::String, true);
        insensitive.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        assert_eq!(
            insensitive.add_row(&[("name".into(), DataValue::String("A".into()))]),
            Ok(1)
        );
        assert_eq!(
            insensitive.add_row(&[("name".into(), DataValue::String("a".into()))]),
            Err(DataTableError::DuplicateValue)
        );
    }

    #[test]
    fn point_indexes_reuse_multiple_columns_and_invalidate_on_append() {
        let mut table = DataTable::new();
        assert!(table.add_column("x".into(), DataKind::Int64, true));
        assert!(table.add_column("y".into(), DataKind::Int64, true));
        table
            .add_row(&[
                ("x".into(), DataValue::Int(1)),
                ("y".into(), DataValue::Int(2)),
            ])
            .unwrap();
        let mut index = super::DataTableIndexCache::default();
        for _ in 0..2 {
            assert_eq!(
                index.point_rows(&table, 1, &DataValue::Int(1)),
                Some(vec![0])
            );
            assert_eq!(
                index.point_rows(&table, 2, &DataValue::Int(2)),
                Some(vec![0])
            );
        }
        assert_eq!(index.point.len(), 2);
        assert!(index.estimated_bytes().0 <= super::MAX_INDEX_BYTES);
        table
            .add_row(&[
                ("x".into(), DataValue::Int(1)),
                ("y".into(), DataValue::Int(2)),
            ])
            .unwrap();
        index.record_append(&table);
        assert_eq!(
            index.point_rows(&table, 1, &DataValue::Int(1)),
            Some(vec![0, 1])
        );
        assert_eq!(
            index.point_rows(&table, 2, &DataValue::Int(2)),
            Some(vec![0, 1])
        );
        for name in ["z", "w", "v"] {
            assert!(table.add_column(name.into(), DataKind::Int64, true));
        }
        index.invalidate_unique();
        for column in 1..=4 {
            assert!(
                index
                    .point_rows(&table, column, &DataValue::Int(0))
                    .is_some()
            );
        }
        assert_eq!(index.point.len(), 4);
        assert!(index.point_rows(&table, 5, &DataValue::Int(0)).is_none());
        assert!(index.point_rows(&table, 1, &DataValue::Int(0)).is_some());
        assert!(index.point_rows(&table, 5, &DataValue::Int(0)).is_none());
        assert!(index.point_rows(&table, 5, &DataValue::Int(0)).is_some());
        assert!(index.point.iter().any(|(column, _, _)| *column == 1));
        assert!(!index.point.iter().any(|(column, _, _)| *column == 2));
    }

    #[test]
    fn compact_unique_index_handles_large_tables_and_hash_collisions() {
        let mut table = DataTable::new();
        assert!(table.add_column("value".into(), DataKind::Int64, true));
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        table.rows = (0..50_000)
            .map(|value| super::DataRow {
                values: vec![Some(DataValue::Int(value)), Some(DataValue::Int(value))],
            })
            .collect();
        let mut index = super::DataTableIndexCache::default();
        index.prepare_unique(&table);
        assert!(index.unique.is_some());
        assert!(index.unique_bytes <= super::MAX_INDEX_BYTES);
        let row = |value| super::DataRow {
            values: vec![Some(DataValue::Int(50_001)), Some(DataValue::Int(value))],
        };
        assert_eq!(
            index.validate_append(&table, &row(42)),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(index.validate_append(&table, &row(50_000)), Ok(()));
        table.rows.push(row(50_000));
        index.record_append(&table);
        assert_eq!(
            index.validate_append(&table, &row(50_000)),
            Err(DataTableError::DuplicateValue)
        );

        let mut collision = super::UniqueIndex {
            slots: vec![0; 16],
            ..Default::default()
        };
        super::UniqueIndex::insert_slot(&mut collision.slots, 1, 0);
        super::UniqueIndex::insert_slot(&mut collision.slots, 2, 0);
        assert!(collision.contains(&table, &row(1), &table.constraints[1], 0));
        assert!(!collision.contains(&table, &row(-1), &table.constraints[1], 0));

        let mut wrap = super::UniqueIndex {
            slots: vec![0; 16],
            ..Default::default()
        };
        let entries = table
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row, value)| {
                let hash = wrap.hash(value, &table.constraints[1], table.case_sensitive)?;
                (hash & 15 == 15).then_some((row, hash))
            })
            .take(3)
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 3);
        for &(row, hash) in &entries {
            super::UniqueIndex::insert_slot(&mut wrap.slots, row as u32 + 1, hash);
            wrap.count += 1;
        }
        assert!(wrap.remove(&table, &table.constraints[1], entries[1].0, entries[1].1));
        for &(row, hash) in &[entries[0], entries[2]] {
            assert!(wrap.contains(&table, &table.rows[row], &table.constraints[1], hash));
        }
    }

    #[test]
    fn indexed_cell_updates_match_constraint_scans() {
        let mut table = DataTable::new();
        assert!(table.set_case_sensitive(false));
        for (name, kind) in [
            ("x", DataKind::Int64),
            ("y", DataKind::Int64),
            ("z", DataKind::String),
            ("other", DataKind::Int64),
        ] {
            assert!(table.add_column(name.into(), kind, true));
        }
        table.constraints.extend([
            UniqueConstraint {
                columns: vec![1],
                primary_key: false,
            },
            UniqueConstraint {
                columns: vec![2, 3],
                primary_key: false,
            },
        ]);
        for i in 0..128 {
            table
                .add_row(&[
                    ("x".into(), DataValue::Int(i)),
                    ("y".into(), DataValue::Int(i % 8)),
                    ("z".into(), DataValue::String(format!("s{i}").into())),
                ])
                .unwrap();
        }
        let mut reference = table.clone();
        let mut index = super::DataTableIndexCache::default();
        let mut bytes = None;
        index.prepare_unique(&table);
        assert!(index.unique.is_some());
        assert!(index.point_rows(&table, 1, &DataValue::Int(42)).is_some());
        for i in 0..512 {
            let row = (i * 37) % 128;
            let (column, value) = match i % 4 {
                0 => (
                    "x",
                    Some(DataValue::Int(if i % 8 == 0 {
                        (i % 128) as i64
                    } else {
                        1000 + i as i64
                    })),
                ),
                1 => ("y", Some(DataValue::Int((i % 8) as i64))),
                2 => ("z", Some(DataValue::String(format!("S{}", i % 128).into()))),
                _ => (
                    "other",
                    if i % 8 == 3 {
                        None
                    } else {
                        Some(DataValue::Int(i as i64))
                    },
                ),
            };
            let name = EraString::from(column);
            if column == "other" {
                assert!(index.point_rows(&table, 1, &DataValue::Int(42)).is_some());
            }
            let expected = reference.set_cell_at_with_limit_cached(
                row,
                &name,
                value.as_ref(),
                super::MAX_DATA_TABLE_BYTES,
                &mut None,
            );
            let actual = table.set_cell_at_with_limit_indexed(
                row,
                &name,
                value.as_ref(),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
                Some(&mut index),
            );
            assert_eq!(actual, expected, "iteration {i}");
            assert_eq!(table.rows, reference.rows, "iteration {i}");
            assert!(index.unique.is_some(), "iteration {i}");
            if column == "other" {
                assert!(index.point.iter().any(|(column, _, _)| *column == 1));
            }
        }
        assert_eq!(
            index.validate_append(&table, &table.rows[42]),
            Err(DataTableError::DuplicateValue)
        );
    }

    #[test]
    fn cached_unique_appends_preserve_utf16_constraint_semantics() {
        let mut table = DataTable::new();
        assert!(table.add_column("name".into(), DataKind::String, true));
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        assert!(table.set_case_sensitive(false));
        let pair = |first, surrogate| {
            vec![(
                EraString::from("name"),
                Some(DataValue::String(EraString::from_utf16([first, surrogate]))),
            )]
        };
        let mut bytes = None;
        let mut index = super::DataTableIndexCache::default();
        assert_eq!(
            table.add_validated_row_at_with_index(
                1,
                &pair(b'a' as u16, 0xd800),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
                &mut index
            ),
            Ok(1)
        );
        assert_eq!(index.row_index(&table, 1), Some(0));
        assert_eq!(
            table.add_validated_row_at_with_index(
                2,
                &pair(b'A' as u16, 0xd800),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
                &mut index
            ),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(
            table.add_validated_row_at_with_index(
                2,
                &pair(b'A' as u16, 0xd801),
                super::MAX_DATA_TABLE_BYTES,
                &mut bytes,
                &mut index
            ),
            Ok(2)
        );
        assert_eq!(index.row_index(&table, 2), Some(1));
        assert_eq!(table.validate_snapshot(), Ok(()));
    }

    #[test]
    fn unique_constraints_match_utf16_comparison_across_case_changes() {
        let raw = |first, surrogate| EraString::from_utf16([first, surrogate]);
        for (left, right, change_allowed) in [
            ("a".into(), "A".into(), false),
            (raw(b'a' as u16, 0xd800), raw(b'A' as u16, 0xd800), false),
            (raw(b'a' as u16, 0xd800), raw(b'A' as u16, 0xd801), true),
        ] {
            for composite in [false, true] {
                let mut table = DataTable::new();
                table.add_column("name".into(), DataKind::String, true);
                table.add_column("group".into(), DataKind::String, true);
                table.constraints.push(UniqueConstraint {
                    columns: if composite { vec![1, 2] } else { vec![1] },
                    primary_key: false,
                });
                let row = |name| {
                    [
                        ("name".into(), DataValue::String(name)),
                        ("group".into(), DataValue::String("same".into())),
                    ]
                };
                let first = table.add_row(&row(left.clone())).unwrap();
                table.add_row(&row(right.clone())).unwrap();
                assert_eq!(table.validate_snapshot(), Ok(()));
                assert_eq!(table.set_case_sensitive(false), change_allowed);
                assert_eq!(table.validate_snapshot(), Ok(()));
                assert_eq!(table.set_row(first, &row(left.clone())), Ok(2));
                assert_eq!(
                    table.add_row(&row(left.clone())),
                    Err(DataTableError::DuplicateValue)
                );
            }
        }
    }

    #[test]
    fn unique_string_keys_follow_value_equality_for_utf16() {
        let values = [
            EraString::from("a"),
            EraString::from("a "),
            EraString::from("a\u{3000}"),
            EraString::from("A"),
            EraString::from("é"),
            EraString::Utf16("e\u{301}".encode_utf16().collect()),
            EraString::from("a�"),
            EraString::from_utf16([b'a' as u16, 0xd800]),
            EraString::from_utf16([b'A' as u16, 0xd800]),
            EraString::from_utf16([b'a' as u16, 0xd801]),
            EraString::from_utf16([b'a' as u16, 0xdc00]),
            EraString::from_utf16([b'a' as u16, 0xd800, 0xdc00]),
        ]
        .map(DataValue::String);
        for case_sensitive in [true, false] {
            for left in &values {
                for right in &values {
                    assert_eq!(
                        unique_value(Some(left), case_sensitive)
                            == unique_value(Some(right), case_sensitive),
                        data_values_equal(Some(left), Some(right), case_sensitive),
                        "left={left:?}, right={right:?}, case_sensitive={case_sensitive}"
                    );
                }
            }
        }
    }

    #[test]
    fn unique_constraints_ignore_trailing_spaces_in_scans_and_indexes() {
        for case_sensitive in [true, false] {
            for composite in [true, false] {
                let mut table = DataTable::new();
                table.case_sensitive = case_sensitive;
                assert!(table.add_column("name".into(), DataKind::String, true));
                assert!(table.add_column("group".into(), DataKind::String, true));
                table.constraints.push(UniqueConstraint {
                    columns: if composite { vec![1, 2] } else { vec![1] },
                    primary_key: false,
                });
                let row = |name: &str| {
                    vec![
                        ("name".into(), DataValue::String(name.into())),
                        ("group".into(), DataValue::String("same".into())),
                    ]
                };
                table.add_row(&row("a")).unwrap();
                let second = table.add_row(&row("b")).unwrap();

                for duplicate in ["a ", "a\u{3000}"] {
                    assert_eq!(
                        table.set_cell(
                            second,
                            "name",
                            Some(&DataValue::String(duplicate.into())),
                            true
                        ),
                        Err(DataTableError::DuplicateValue)
                    );
                    assert_eq!(
                        table.cell(second, "name", true),
                        Some(&Some(DataValue::String("b".into())))
                    );

                    let values = [
                        ("name".into(), Some(DataValue::String(duplicate.into()))),
                        ("group".into(), Some(DataValue::String("same".into()))),
                    ];
                    let mut allocation = None;
                    let mut index = super::DataTableIndexCache::default();
                    assert_eq!(
                        table.add_validated_row_at_with_index(
                            3,
                            &values,
                            super::MAX_DATA_TABLE_BYTES,
                            &mut allocation,
                            &mut index,
                        ),
                        Err(DataTableError::DuplicateValue)
                    );
                }
                table.add_row(&row(" a")).unwrap();
                table.add_row(&row("c")).unwrap();
                assert_eq!(table.validate_snapshot(), Ok(()));
            }
        }
    }

    #[test]
    fn nocase_conflict_remains_queryable_and_repairable() {
        let mut table = DataTable::new();
        assert!(table.add_column("name".into(), DataKind::String, true));
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        let first = table
            .add_row(&[("name".into(), DataValue::String("a".into()))])
            .unwrap();
        let second = table
            .add_row(&[("name".into(), DataValue::String("A".into()))])
            .unwrap();
        assert!(!table.set_case_sensitive(false));
        assert!(!table.case_sensitive);
        assert!(table.has_constraint_conflict());
        assert_eq!(table.validate_snapshot(), Ok(()));
        assert!(table.set_case_sensitive(false));
        assert_eq!(
            table.set_cell(first, "name", Some(&DataValue::String("a ".into())), true),
            Ok(())
        );
        assert!(table.has_constraint_conflict());
        assert_eq!(
            table.set_cell(second, "name", Some(&DataValue::String("c".into())), true),
            Ok(())
        );
        assert!(!table.has_constraint_conflict());
        assert_eq!(table.validate_snapshot(), Ok(()));
        assert_eq!(
            table.set_cell(second, "name", Some(&DataValue::String("A".into())), true),
            Err(DataTableError::DuplicateValue)
        );
    }

    #[test]
    fn unique_constraint_updates_are_atomic() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.add_column("note".into(), DataKind::String, true);
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        let first = table
            .add_row(&[("name".into(), DataValue::String("first".into()))])
            .unwrap();
        let second = table
            .add_row(&[
                ("name".into(), DataValue::String("second".into())),
                ("note".into(), DataValue::String("original".into())),
            ])
            .unwrap();
        assert_eq!(
            table.set_row_nullable(
                second,
                &[
                    ("note".into(), None),
                    ("name".into(), Some(DataValue::String("first".into())),),
                ],
            ),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(
            table.cell(second, "note", true),
            Some(&Some(DataValue::String("original".into())))
        );
        assert_eq!(
            table.set_cell(
                second,
                "name",
                Some(&DataValue::String("first".into())),
                true,
            ),
            Err(DataTableError::DuplicateValue)
        );
        assert_eq!(
            table.cell(second, "name", true),
            Some(&Some(DataValue::String("second".into())))
        );
        assert!(table.contains_row(first));
    }

    #[test]
    fn composite_unique_constraints_reject_duplicate_tuples_only() {
        let mut table = DataTable::new();
        table.add_column("a".into(), DataKind::String, false);
        table.add_column("b".into(), DataKind::String, false);
        table.constraints.push(UniqueConstraint {
            columns: vec![1, 2],
            primary_key: false,
        });
        table
            .add_row(&[
                ("a".into(), DataValue::String("left".into())),
                ("b".into(), DataValue::String("one".into())),
            ])
            .unwrap();
        table
            .add_row(&[
                ("a".into(), DataValue::String("left".into())),
                ("b".into(), DataValue::String("two".into())),
            ])
            .unwrap();
        assert_eq!(
            table.add_row(&[
                ("a".into(), DataValue::String("left".into())),
                ("b".into(), DataValue::String("one".into())),
            ]),
            Err(DataTableError::DuplicateValue)
        );
    }

    #[test]
    fn invariant_collation_handles_ignorable_soft_hyphen_and_case_mode() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        table
            .add_row(&[("name".into(), DataValue::String("ab".into()))])
            .unwrap();
        assert_eq!(
            table.add_row(&[("name".into(), DataValue::String("a\u{00ad}b".into()))]),
            Err(DataTableError::DuplicateValue)
        );

        let mut sensitive = DataTable::new();
        sensitive.add_column("name".into(), DataKind::String, true);
        sensitive
            .add_row(&[("name".into(), DataValue::String("A".into()))])
            .unwrap();
        assert_eq!(
            sensitive.add_row(&[("name".into(), DataValue::String("a".into()))]),
            Ok(2)
        );
    }

    #[test]
    fn raw_utf16_table_names_columns_and_cells_remain_distinct() {
        let mut tables = DataTables::new();
        let raw_name = EraString::from_utf16([0xd800]);
        let replacement = EraString::from("�");
        tables.insert(raw_name.clone(), DataTable::new());
        tables.insert(replacement.clone(), DataTable::new());
        assert_eq!(tables.len(), 2);

        let mut table = DataTable::new();
        let raw_column = EraString::from_utf16([
            b'f' as u16,
            b'i' as u16,
            b'e' as u16,
            b'l' as u16,
            b'd' as u16,
            0xd801,
        ]);
        assert!(table.add_column_era(raw_column.clone(), DataKind::String, true));
        let position_column = EraString::from_utf16([
            b'f' as u16,
            0xd801,
            b'i' as u16,
            b'e' as u16,
            b'l' as u16,
            b'd' as u16,
        ]);
        assert!(table.add_column_era(position_column.clone(), DataKind::String, true));
        let unit_column = EraString::from_utf16([
            b'f' as u16,
            b'i' as u16,
            b'e' as u16,
            b'l' as u16,
            b'd' as u16,
            0xd802,
        ]);
        assert!(table.add_column_era(unit_column.clone(), DataKind::String, true));
        let uppercase_raw = EraString::from_utf16([
            b'F' as u16,
            b'I' as u16,
            b'E' as u16,
            b'L' as u16,
            b'D' as u16,
            0xd801,
        ]);
        assert_eq!(table.column_index_era(&uppercase_raw), Some(1));
        assert_eq!(table.column_index_era(&position_column), Some(2));
        assert_eq!(table.column_index_era(&unit_column), Some(3));
        assert_eq!(
            table.column_index_era(&EraString::from_utf16([
                b'f' as u16,
                b'i' as u16,
                b'e' as u16,
                b'l' as u16,
                b'd' as u16,
                0xfffd,
            ])),
            None
        );
        let raw_value = EraString::from_utf16([0xd802]);
        table
            .add_row_era(&[(raw_column.clone(), DataValue::String(raw_value.clone()))])
            .unwrap();
        assert_eq!(
            table.cell_era(0, &raw_column, false),
            Some(&Some(DataValue::String(raw_value)))
        );
    }
}
