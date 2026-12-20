use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    mem::size_of,
};

use crate::data_table::{
    DataKind, DataTable, DataValue, DateTimeValue, DecimalValue, Float32Value, Float64Value,
    compare_text, parse_boolean_word,
};
use brera_core::EraString;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const MAX_DATA_TABLE_QUERY_BYTES: usize = 256 * 1024;
const MAX_DATA_TABLE_QUERY_TOKENS: usize = 16 * 1024;
const MAX_DATA_TABLE_QUERY_NESTING: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataTableQueryError {
    Filter(String),
    Sort(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Token {
    Identifier(String),
    QuotedIdentifier(String),
    Integer(i64),
    Decimal(DecimalValue),
    Float(Float64Value),
    InvalidInteger(String),
    InvalidNumber(String),
    Invalid(String),
    String(String),
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    Not,
    Like,
    Is,
    In,
    Null,
    Plus,
    Minus,
    Multiply,
    Divide,
    Modulo,
    Comma,
    LeftParen,
    RightParen,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Compare {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Predicate {
    Compare {
        left: ScalarExpr,
        operation: Compare,
        right: ScalarExpr,
    },
    Like {
        value: ScalarExpr,
        pattern: String,
        negated: bool,
    },
    Null {
        value: ScalarExpr,
        negated: bool,
    },
    In {
        value: ScalarExpr,
        choices: Vec<ScalarExpr>,
        negated: bool,
    },
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
    Not(Box<Self>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ScalarExpr {
    Column(usize),
    Value(Option<DataValue>),
    Len(Box<Self>),
    Trim(Box<Self>),
    Substring {
        value: Box<Self>,
        start: Box<Self>,
        length: Box<Self>,
    },
    IsNull(Box<Self>, Box<Self>),
    Convert {
        value: Box<Self>,
        kind: ConvertKind,
    },
    Positive(Box<Self>),
    Negate(Box<Self>),
    Binary {
        left: Box<Self>,
        operation: ScalarOperation,
        right: Box<Self>,
    },
    Iif {
        condition: Box<Predicate>,
        when_true: Box<Self>,
        when_false: Box<Self>,
    },
    Aggregate {
        operation: AggregateOperation,
        column: usize,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ScalarOperation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum AggregateOperation {
    Count,
    Sum,
    Average,
    Min,
    Max,
}

struct EvaluationContext<'a> {
    table: &'a DataTable,
    aggregates: HashMap<(AggregateOperation, usize), Option<QueryValue>>,
    // Constant subexpressions can fail before row-level short-circuiting.
    preparing_constants: bool,
}

impl<'a> EvaluationContext<'a> {
    fn new(table: &'a DataTable) -> Self {
        Self {
            table,
            aggregates: HashMap::new(),
            preparing_constants: false,
        }
    }

    fn aggregate(
        &mut self,
        operation: AggregateOperation,
        column: usize,
    ) -> Result<Option<QueryValue>, DataTableQueryError> {
        let key = (operation, column);
        if let Some(value) = self.aggregates.get(&key) {
            return Ok(value.clone());
        }
        let value = evaluate_aggregate(self.table, operation, column)?.map(|value| match value {
            DataValue::Int(value) => QueryValue::Int(
                value,
                match operation {
                    AggregateOperation::Count => IntKind::I32,
                    AggregateOperation::Sum => IntKind::I64,
                    _ => IntKind::from_column(self.table.columns[column].kind),
                },
            ),
            _ => query_value(&value),
        });
        self.aggregates.insert(key, value.clone());
        Ok(value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConvertKind {
    String,
    Integer { minimum: i64, maximum: i64 },
    Single,
    Double,
    Boolean,
    Decimal,
    DateTime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ScalarKind {
    Integer,
    Float,
    Boolean,
    String,
    Decimal,
    DateTime,
    Null,
    Any,
}

#[derive(Clone, Copy, Debug)]
enum IntKind {
    I8,
    U8,
    I16,
    I32,
    I64,
}

impl IntKind {
    fn from_column(kind: DataKind) -> Self {
        match kind {
            DataKind::Int8 => Self::I8,
            DataKind::Int16 => Self::I16,
            DataKind::Int32 => Self::I32,
            _ => Self::I64,
        }
    }

    fn promote(self, other: Self) -> Self {
        use IntKind::*;
        match (self, other) {
            (I64, _) | (_, I64) => I64,
            (I32, _) | (_, I32) => I32,
            (I16, _) | (_, I16) | (I8, U8) | (U8, I8) => I16,
            (U8, U8) => U8,
            (I8, I8) => I8,
        }
    }

    fn contains(self, value: i64) -> bool {
        match self {
            Self::I8 => i8::try_from(value).is_ok(),
            Self::U8 => u8::try_from(value).is_ok(),
            Self::I16 => i16::try_from(value).is_ok(),
            Self::I32 => i32::try_from(value).is_ok(),
            Self::I64 => true,
        }
    }
}

#[derive(Clone, Debug)]
enum QueryValue {
    Int(i64, IntKind),
    Single(f32),
    Float(f64),
    Boolean(bool),
    String(Vec<u16>),
    Decimal(DecimalValue),
    DateTime(DateTimeValue),
}

impl QueryValue {
    fn string(value: &EraString) -> Self {
        Self::String(value.to_utf16())
    }
}

fn query_value(value: &DataValue) -> QueryValue {
    match value {
        DataValue::Int(value) => QueryValue::Int(*value, IntKind::I64),
        DataValue::String(value) => QueryValue::string(value),
        DataValue::Boolean(value) => QueryValue::Boolean(*value),
        DataValue::Single(value) => QueryValue::Single(value.get()),
        DataValue::Double(value) => QueryValue::Float(value.get()),
        DataValue::Decimal(value) => QueryValue::Decimal(*value),
        DataValue::DateTime(value) => QueryValue::DateTime(*value),
    }
}

fn trim_utf16(mut value: Vec<u16>) -> Vec<u16> {
    let is_space = |unit: u16| char::from_u32(u32::from(unit)).is_some_and(char::is_whitespace);
    let start = value
        .iter()
        .position(|unit| !is_space(*unit))
        .unwrap_or(value.len());
    let end = value
        .iter()
        .rposition(|unit| !is_space(*unit))
        .map_or(start, |index| index + 1);
    value.drain(end..);
    value.drain(..start);
    value
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SortColumn {
    column: usize,
    descending: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DataTableQueryPlan {
    predicate: Option<Predicate>,
    sort: Vec<SortColumn>,
}

impl DataTableQueryPlan {
    pub(crate) fn point_key(&self) -> Option<(usize, DataValue)> {
        match self.predicate.as_ref()? {
            Predicate::Compare {
                left,
                operation: Compare::Equal,
                right,
            } => match (left, right) {
                (
                    ScalarExpr::Column(column),
                    ScalarExpr::Value(Some(value @ (DataValue::Int(_) | DataValue::String(_)))),
                )
                | (
                    ScalarExpr::Value(Some(value @ (DataValue::Int(_) | DataValue::String(_)))),
                    ScalarExpr::Column(column),
                ) => Some((*column, value.clone())),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.sort.capacity().saturating_mul(size_of::<SortColumn>()))
            .saturating_add(self.predicate.as_ref().map_or(0, Predicate::memory_bytes))
    }
}

impl Predicate {
    fn index_candidates(&self, candidates: &mut HashMap<usize, bool>) -> bool {
        match self {
            Self::Or(_, _) => false,
            Self::And(left, right) => {
                left.index_candidates(candidates) && right.index_candidates(candidates)
            }
            Self::Compare {
                left,
                operation,
                right,
            } if *operation != Compare::NotEqual => {
                let column = match (left, right) {
                    (ScalarExpr::Column(column), value) | (value, ScalarExpr::Column(column))
                        if value.is_constant() && !matches!(value, ScalarExpr::Value(None)) =>
                    {
                        Some(*column)
                    }
                    _ => None,
                };
                if let Some(column) = column {
                    let equality = *operation == Compare::Equal;
                    candidates
                        .entry(column)
                        .and_modify(|value| *value |= equality)
                        .or_insert(equality);
                }
                true
            }
            _ => true,
        }
    }

    fn contains_in(&self) -> bool {
        match self {
            Self::In { .. } => true,
            Self::And(left, right) | Self::Or(left, right) => {
                left.contains_in() || right.contains_in()
            }
            _ => false,
        }
    }

    fn is_constant(&self) -> bool {
        match self {
            Self::Compare { left, right, .. } => left.is_constant() && right.is_constant(),
            Self::Like { value, .. } | Self::Null { value, .. } => value.is_constant(),
            Self::In { value, choices, .. } => {
                value.is_constant() && choices.iter().all(ScalarExpr::is_constant)
            }
            Self::And(left, right) | Self::Or(left, right) => {
                left.is_constant() && right.is_constant()
            }
            Self::Not(value) => value.is_constant(),
        }
    }

    fn evaluate_constant_subexpressions(
        &self,
        context: &mut EvaluationContext<'_>,
        row: &[Option<DataValue>],
    ) -> Result<(), DataTableQueryError> {
        if self.is_constant() {
            self.matches(context, row)?;
            return Ok(());
        }
        match self {
            Self::Compare { left, right, .. } => {
                left.evaluate_constant_subexpressions(context, row)?;
                right.evaluate_constant_subexpressions(context, row)?;
            }
            Self::Like { value, .. } | Self::Null { value, .. } => {
                value.evaluate_constant_subexpressions(context, row)?;
            }
            Self::In { value, choices, .. } => {
                value.evaluate_constant_subexpressions(context, row)?;
                for choice in choices {
                    choice.evaluate_constant_subexpressions(context, row)?;
                }
            }
            Self::And(left, right) | Self::Or(left, right) => {
                left.evaluate_constant_subexpressions(context, row)?;
                right.evaluate_constant_subexpressions(context, row)?;
            }
            Self::Not(value) => value.evaluate_constant_subexpressions(context, row)?,
        }
        Ok(())
    }

    fn memory_bytes(&self) -> usize {
        size_of::<Self>().saturating_add(match self {
            Self::Compare { left, right, .. } => {
                left.memory_bytes().saturating_add(right.memory_bytes())
            }
            Self::Like { value, pattern, .. } => {
                value.memory_bytes().saturating_add(pattern.capacity())
            }
            Self::Null { value, .. } => value.memory_bytes(),
            Self::In { value, choices, .. } => {
                let unused = choices
                    .capacity()
                    .saturating_sub(choices.len())
                    .saturating_mul(size_of::<ScalarExpr>());
                choices.iter().fold(
                    value.memory_bytes().saturating_add(unused),
                    |bytes, choice| bytes.saturating_add(choice.memory_bytes()),
                )
            }
            Self::And(left, right) | Self::Or(left, right) => {
                left.memory_bytes().saturating_add(right.memory_bytes())
            }
            Self::Not(value) => value.memory_bytes(),
        })
    }

    fn referenced_columns(&self, columns: &mut Vec<usize>) {
        match self {
            Self::Compare { left, right, .. } => {
                left.referenced_columns(columns);
                right.referenced_columns(columns);
            }
            Self::Like { value, .. } | Self::Null { value, .. } => {
                value.referenced_columns(columns);
            }
            Self::In { value, choices, .. } => {
                value.referenced_columns(columns);
                for choice in choices {
                    choice.referenced_columns(columns);
                }
            }
            Self::And(left, right) | Self::Or(left, right) => {
                left.referenced_columns(columns);
                right.referenced_columns(columns);
            }
            Self::Not(value) => value.referenced_columns(columns),
        }
    }
}

impl ScalarExpr {
    fn is_constant(&self) -> bool {
        match self {
            Self::Column(_) | Self::Aggregate { .. } => false,
            Self::Value(_) => true,
            Self::Len(value)
            | Self::Trim(value)
            | Self::Positive(value)
            | Self::Negate(value)
            | Self::Convert { value, .. } => value.is_constant(),
            Self::Substring {
                value,
                start,
                length,
            } => value.is_constant() && start.is_constant() && length.is_constant(),
            Self::IsNull(value, replacement)
            | Self::Binary {
                left: value,
                right: replacement,
                ..
            } => value.is_constant() && replacement.is_constant(),
            Self::Iif {
                condition,
                when_true,
                when_false,
            } => condition.is_constant() && when_true.is_constant() && when_false.is_constant(),
        }
    }

    fn evaluate_constant_subexpressions(
        &self,
        context: &mut EvaluationContext<'_>,
        row: &[Option<DataValue>],
    ) -> Result<(), DataTableQueryError> {
        if self.is_constant() {
            self.evaluate(context, row)?;
            return Ok(());
        }
        match self {
            Self::Column(_) | Self::Value(_) | Self::Aggregate { .. } => {}
            Self::Len(value)
            | Self::Trim(value)
            | Self::Positive(value)
            | Self::Negate(value)
            | Self::Convert { value, .. } => {
                value.evaluate_constant_subexpressions(context, row)?;
            }
            Self::Substring {
                value,
                start,
                length,
            } => {
                value.evaluate_constant_subexpressions(context, row)?;
                start.evaluate_constant_subexpressions(context, row)?;
                length.evaluate_constant_subexpressions(context, row)?;
            }
            Self::IsNull(value, replacement)
            | Self::Binary {
                left: value,
                right: replacement,
                ..
            } => {
                value.evaluate_constant_subexpressions(context, row)?;
                replacement.evaluate_constant_subexpressions(context, row)?;
            }
            Self::Iif {
                condition,
                when_true,
                when_false,
            } => {
                condition.evaluate_constant_subexpressions(context, row)?;
                when_true.evaluate_constant_subexpressions(context, row)?;
                when_false.evaluate_constant_subexpressions(context, row)?;
            }
        }
        Ok(())
    }

    fn memory_bytes(&self) -> usize {
        size_of::<Self>().saturating_add(match self {
            Self::Len(value) | Self::Trim(value) | Self::Positive(value) | Self::Negate(value) => {
                value.memory_bytes()
            }
            Self::Substring {
                value,
                start,
                length,
            } => value
                .memory_bytes()
                .saturating_add(start.memory_bytes())
                .saturating_add(length.memory_bytes()),
            Self::IsNull(value, replacement) => value
                .memory_bytes()
                .saturating_add(replacement.memory_bytes()),
            Self::Convert { value, .. } => value.memory_bytes(),
            Self::Binary { left, right, .. } => {
                left.memory_bytes().saturating_add(right.memory_bytes())
            }
            Self::Iif {
                condition,
                when_true,
                when_false,
            } => condition
                .memory_bytes()
                .saturating_add(when_true.memory_bytes())
                .saturating_add(when_false.memory_bytes()),
            Self::Value(Some(DataValue::String(value))) => value.utf16_len().saturating_mul(2),
            Self::Column(_) | Self::Value(_) | Self::Aggregate { .. } => 0,
        })
    }

    fn referenced_columns(&self, columns: &mut Vec<usize>) {
        match self {
            Self::Column(column) | Self::Aggregate { column, .. } => columns.push(*column),
            Self::Value(_) => {}
            Self::Len(value)
            | Self::Trim(value)
            | Self::Positive(value)
            | Self::Negate(value)
            | Self::Convert { value, .. } => value.referenced_columns(columns),
            Self::Substring {
                value,
                start,
                length,
            } => {
                value.referenced_columns(columns);
                start.referenced_columns(columns);
                length.referenced_columns(columns);
            }
            Self::IsNull(value, replacement) => {
                value.referenced_columns(columns);
                replacement.referenced_columns(columns);
            }
            Self::Binary { left, right, .. } => {
                left.referenced_columns(columns);
                right.referenced_columns(columns);
            }
            Self::Iif {
                condition,
                when_true,
                when_false,
            } => {
                condition.referenced_columns(columns);
                when_true.referenced_columns(columns);
                when_false.referenced_columns(columns);
            }
        }
    }
}

impl DataTable {
    pub fn select_ids(
        &self,
        filter: Option<&str>,
        sort: Option<&str>,
    ) -> Result<Vec<i64>, DataTableQueryError> {
        let plan = self.compile_query(filter, sort)?;
        self.select_ids_with_plan(&plan)
    }

    pub(crate) fn compile_query(
        &self,
        filter: Option<&str>,
        sort: Option<&str>,
    ) -> Result<DataTableQueryPlan, DataTableQueryError> {
        if filter.is_some_and(|value| value.len() > MAX_DATA_TABLE_QUERY_BYTES) {
            return Err(DataTableQueryError::Filter(
                "DataTable filter exceeds the query size limit".into(),
            ));
        }
        if sort.is_some_and(|value| value.len() > MAX_DATA_TABLE_QUERY_BYTES) {
            return Err(DataTableQueryError::Sort(
                "DataTable sort exceeds the query size limit".into(),
            ));
        }
        let predicate = filter
            .filter(|value| !value.trim().is_empty())
            .map(|value| FilterParser::new(self, value).parse())
            .transpose()?;
        if let Some(predicate) = predicate.as_ref() {
            let mut context = EvaluationContext::new(self);
            context.preparing_constants = true;
            predicate.evaluate_constant_subexpressions(&mut context, &[])?;
        }
        let sort = self.parse_sort(sort.unwrap_or_default())?;
        Ok(DataTableQueryPlan { predicate, sort })
    }

    pub(crate) fn select_ids_with_plan(
        &self,
        plan: &DataTableQueryPlan,
    ) -> Result<Vec<i64>, DataTableQueryError> {
        self.select_ids_with_plan_and_limit(plan, crate::data_table::MAX_DATA_TABLE_BYTES)
    }

    pub(crate) fn select_ids_with_plan_and_limit(
        &self,
        plan: &DataTableQueryPlan,
        allocation_limit: usize,
    ) -> Result<Vec<i64>, DataTableQueryError> {
        self.select_ids_with_plan_and_candidate(plan, allocation_limit, None)
    }

    pub(crate) fn select_ids_with_plan_and_candidate(
        &self,
        plan: &DataTableQueryPlan,
        allocation_limit: usize,
        candidate: Option<&[usize]>,
    ) -> Result<Vec<i64>, DataTableQueryError> {
        let mut filter_columns = Vec::new();
        if let Some(predicate) = &plan.predicate {
            predicate.referenced_columns(&mut filter_columns);
            filter_columns.sort_unstable();
            filter_columns.dedup();
            if candidate.is_none() {
                self.validate_query_strings(&filter_columns, false)?;
            }
        }
        let (sort, retained_index) = self.select_index_plan(plan, &filter_columns);
        let sort_columns = sort.iter().map(|sort| sort.column).collect::<Vec<_>>();
        self.validate_query_strings(&sort_columns, !plan.sort.is_empty())?;
        let mut rows = Vec::new();
        let mut context = EvaluationContext::new(self);
        let candidates: Box<dyn Iterator<Item = &crate::data_table::DataRow> + '_> = match candidate
        {
            Some(indices) => Box::new(indices.iter().filter_map(|index| self.rows.get(*index))),
            None => Box::new(self.rows.iter()),
        };
        for row in candidates {
            if match &plan.predicate {
                Some(predicate) => predicate
                    .matches(&mut context, &row.values)?
                    .unwrap_or(false),
                None => true,
            } {
                rows.push(row);
            }
        }
        if !sort.is_empty() {
            let compare = |left: &&crate::data_table::DataRow,
                           right: &&crate::data_table::DataRow| {
                sort.iter()
                    .map(|sort| {
                        let order = compare_optional(
                            left.values.get(sort.column).and_then(Option::as_ref),
                            right.values.get(sort.column).and_then(Option::as_ref),
                            self.case_sensitive,
                        );
                        if sort.descending {
                            order.reverse()
                        } else {
                            order
                        }
                    })
                    .find(|order| *order != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            };
            if !rows.is_sorted_by(|left, right| compare(left, right) != Ordering::Greater) {
                rows.sort_by(compare);
            }
        }
        if let Some(index) = retained_index
            && !self.retain_select_index(index, allocation_limit)
        {
            let message = "DataTable select index metadata exceeds its allocation budget".into();
            return Err(if plan.sort.is_empty() {
                DataTableQueryError::Filter(message)
            } else {
                DataTableQueryError::Sort(message)
            });
        }
        Ok(rows
            .into_iter()
            .filter_map(|row| match row.values.first().and_then(Option::as_ref) {
                Some(DataValue::Int(id)) => Some(*id),
                _ => None,
            })
            .collect())
    }

    fn select_index_plan(
        &self,
        plan: &DataTableQueryPlan,
        filter_columns: &[usize],
    ) -> (Vec<SortColumn>, Option<Vec<(u32, bool)>>) {
        let mut candidates = HashMap::new();
        let indexable = plan
            .predicate
            .as_ref()
            .is_some_and(|predicate| predicate.index_candidates(&mut candidates))
            && !candidates.is_empty();
        if !indexable {
            candidates.clear();
        }
        let history = self.select_indexes.borrow();
        let indexes = self
            .constraints
            .iter()
            .map(|constraint| {
                constraint
                    .columns
                    .iter()
                    .copied()
                    .map(|column| SortColumn {
                        column,
                        descending: false,
                    })
                    .collect::<Vec<_>>()
            })
            .chain(history.iter().map(|index| {
                index
                    .iter()
                    .map(|&(column, descending)| SortColumn {
                        column: column as usize,
                        descending,
                    })
                    .collect::<Vec<_>>()
            }))
            .collect::<Vec<_>>();
        let matches_sort = |index: &[SortColumn]| {
            if index.len() < plan.sort.len() {
                return false;
            }
            let mut matched = 0;
            for field in index {
                if matched == plan.sort.len() {
                    break;
                }
                if *field == plan.sort[matched] {
                    matched += 1;
                } else if !candidates.get(&field.column).copied().unwrap_or(false) {
                    return false;
                }
            }
            matched == plan.sort.len()
        };
        let mut selected = None;
        if indexable {
            let mut matched = 0_usize;
            let mut sort_priority = true;
            for index in &indexes {
                let mut count = 0;
                for field in index.iter().take(filter_columns.len()) {
                    let Some(equality) = candidates.get(&field.column) else {
                        break;
                    };
                    count += 1;
                    if !*equality {
                        break;
                    }
                }
                if count > matched || count == matched && !sort_priority {
                    matched = count;
                    sort_priority = matches_sort(index);
                    selected = Some(index.clone());
                }
            }
        }
        if selected.is_none() && (!plan.sort.is_empty() || !indexable) {
            selected = indexes.iter().find(|index| matches_sort(index)).cloned();
        }
        if let Some(index) = selected {
            return (
                if matches_sort(&index) {
                    index
                } else {
                    plan.sort.clone()
                },
                None,
            );
        }
        let all_equal = indexable
            && filter_columns
                .iter()
                .all(|column| candidates.get(column).copied().unwrap_or(false));
        let filter_set = filter_columns.iter().copied().collect::<HashSet<_>>();
        let sort_set = plan
            .sort
            .iter()
            .map(|field| field.column)
            .collect::<HashSet<_>>();
        let mut fields = Vec::new();
        if all_equal {
            fields.extend(filter_columns.iter().copied().map(|column| SortColumn {
                column,
                descending: false,
            }));
        }
        fields.extend(
            plan.sort
                .iter()
                .copied()
                .filter(|field| !all_equal || !filter_set.contains(&field.column)),
        );
        if !all_equal {
            fields.extend(
                filter_columns
                    .iter()
                    .copied()
                    .filter(|column| !sort_set.contains(column))
                    .map(|column| SortColumn {
                        column,
                        descending: false,
                    }),
            );
        }
        let retain = (all_equal && !plan.predicate.as_ref().is_some_and(Predicate::contains_in)
            || filter_columns.is_empty())
            && !fields.is_empty();
        let retained = retain.then(|| {
            fields
                .iter()
                .map(|field| (field.column as u32, field.descending))
                .collect()
        });
        (fields, retained)
    }

    fn validate_query_strings(
        &self,
        columns: &[usize],
        sort: bool,
    ) -> Result<(), DataTableQueryError> {
        if !columns.iter().any(|&column| {
            self.columns
                .get(column)
                .is_some_and(|column| column.kind == DataKind::String)
        }) {
            return Ok(());
        }
        for row in &self.rows {
            for &column in columns {
                if let Some(DataValue::String(value)) =
                    row.values.get(column).and_then(Option::as_ref)
                    && value.as_str().is_none()
                {
                    return Err(if sort {
                        DataTableQueryError::Sort(
                            "DataTable query column contains invalid UTF-16".into(),
                        )
                    } else {
                        DataTableQueryError::Filter(
                            "DataTable query column contains invalid UTF-16".into(),
                        )
                    });
                }
            }
        }
        Ok(())
    }

    fn parse_sort(&self, source: &str) -> Result<Vec<SortColumn>, DataTableQueryError> {
        if source.trim().is_empty() {
            return Ok(Vec::new());
        }
        split_sort_items(source)?
            .into_iter()
            .map(|item| {
                let (name, rest) = parse_sort_name(&item)?;
                let column = self.column_index(&name).ok_or_else(|| {
                    DataTableQueryError::Sort(format!("unknown sort column {name}"))
                })?;
                let mut parts = rest.split_whitespace();
                let descending = match parts.next() {
                    None => false,
                    Some(direction) if direction.eq_ignore_ascii_case("ASC") => false,
                    Some(direction) if direction.eq_ignore_ascii_case("DESC") => true,
                    Some(direction) => {
                        return Err(DataTableQueryError::Sort(format!(
                            "invalid sort direction {direction}"
                        )));
                    }
                };
                if let Some(extra) = parts.next() {
                    return Err(DataTableQueryError::Sort(format!(
                        "unexpected sort token {extra}"
                    )));
                }
                Ok(SortColumn { column, descending })
            })
            .collect()
    }
}

impl Predicate {
    fn matches(
        &self,
        context: &mut EvaluationContext<'_>,
        row: &[Option<DataValue>],
    ) -> Result<Option<bool>, DataTableQueryError> {
        Ok(match self {
            Self::Compare {
                left,
                operation,
                right,
            } => left
                .evaluate(context, row)?
                .zip(right.evaluate(context, row)?)
                .map(|(left, right)| {
                    validate_numeric_string_pair(&left, &right)?;
                    validate_boolean_string_pair(&left, &right)?;
                    if !matches!(operation, Compare::Equal | Compare::NotEqual)
                        && uses_boolean_comparison(&left, &right)
                    {
                        return Err(DataTableQueryError::Filter(
                            "Boolean values only support equality comparisons".into(),
                        ));
                    }
                    Ok(compare_filter_values(
                        &left,
                        &right,
                        context.table.case_sensitive,
                        &context.table.timezone,
                    )?
                    .is_some_and(|order| match operation {
                        Compare::Equal => order == Ordering::Equal,
                        Compare::NotEqual => order != Ordering::Equal,
                        Compare::Less => order == Ordering::Less,
                        Compare::LessEqual => order != Ordering::Greater,
                        Compare::Greater => order == Ordering::Greater,
                        Compare::GreaterEqual => order != Ordering::Less,
                    }))
                })
                .transpose()?,
            Self::Like {
                value,
                pattern,
                negated,
            } => {
                let Some(value) = value.evaluate(context, row)? else {
                    return Ok(None);
                };
                let QueryValue::String(value) = value else {
                    return Ok(None);
                };
                let matches = like(&value, pattern, context.table.case_sensitive)?;
                Some(matches != *negated)
            }
            Self::Null { value, negated } => {
                Some(value.evaluate(context, row)?.is_none() != *negated)
            }
            Self::In {
                value,
                choices,
                negated,
            } => {
                let value = value.evaluate(context, row)?;
                if context.preparing_constants {
                    for choice in choices {
                        if choice.is_constant() {
                            choice.evaluate(context, row)?;
                        }
                    }
                }
                let Some(value) = value else {
                    return Ok(None);
                };
                let mut matches = false;
                for choice in choices {
                    if let Some(mut choice) = choice.evaluate(context, row)? {
                        if matches!(value, QueryValue::String(_))
                            && !matches!(choice, QueryValue::DateTime(_))
                        {
                            choice = convert_value(
                                choice,
                                ConvertKind::String,
                                &context.table.timezone,
                            )?;
                        } else if matches!(value, QueryValue::Boolean(_))
                            && !matches!(choice, QueryValue::Boolean(_) | QueryValue::String(_))
                        {
                            return Err(DataTableQueryError::Filter(
                                "Boolean IN values must be Boolean or Boolean strings".into(),
                            ));
                        }
                        validate_numeric_string_pair(&value, &choice)?;
                        validate_boolean_string_pair(&value, &choice)?;
                        if compare_filter_values(
                            &value,
                            &choice,
                            context.table.case_sensitive,
                            &context.table.timezone,
                        )? == Some(Ordering::Equal)
                        {
                            matches = true;
                            break;
                        }
                    }
                }
                Some(matches != *negated)
            }
            Self::And(left, right) => {
                let left = left.matches(context, row)?;
                match left {
                    Some(false) if !context.preparing_constants => Some(false),
                    None if !context.preparing_constants => None,
                    None => {
                        right.matches(context, row)?;
                        None
                    }
                    Some(false) => {
                        right.matches(context, row)?;
                        Some(false)
                    }
                    Some(true) => right.matches(context, row)?,
                }
            }
            Self::Or(left, right) => {
                let left = left.matches(context, row)?;
                if left == Some(true) && !context.preparing_constants {
                    Some(true)
                } else {
                    let right = right.matches(context, row)?;
                    match (left, right) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (None, None) => None,
                        _ => Some(false),
                    }
                }
            }
            Self::Not(predicate) => predicate.matches(context, row)?.map(|value| !value),
        })
    }
}

impl ScalarExpr {
    fn evaluate(
        &self,
        context: &mut EvaluationContext<'_>,
        row: &[Option<DataValue>],
    ) -> Result<Option<QueryValue>, DataTableQueryError> {
        Ok(match self {
            Self::Column(column) => {
                row.get(*column)
                    .and_then(|value| value.as_ref())
                    .map(|value| match value {
                        DataValue::Int(value) => QueryValue::Int(
                            *value,
                            IntKind::from_column(context.table.columns[*column].kind),
                        ),
                        _ => query_value(value),
                    })
            }
            Self::Value(value) => value.as_ref().map(|value| match value {
                DataValue::Int(value) => QueryValue::Int(
                    *value,
                    if (-i64::from(i32::MAX)..=i64::from(i32::MAX)).contains(value) {
                        IntKind::I32
                    } else {
                        IntKind::I64
                    },
                ),
                _ => query_value(value),
            }),
            Self::Len(value) => match value.evaluate(context, row)? {
                Some(QueryValue::String(value)) => {
                    Some(QueryValue::Int(value.len() as i64, IntKind::I32))
                }
                None => None,
                _ => {
                    return Err(DataTableQueryError::Filter(
                        "LEN requires a string expression".into(),
                    ));
                }
            },
            Self::Trim(value) => match value.evaluate(context, row)? {
                Some(QueryValue::String(value)) => Some(QueryValue::String(trim_utf16(value))),
                None => None,
                _ => {
                    return Err(DataTableQueryError::Filter(
                        "TRIM requires a string expression".into(),
                    ));
                }
            },
            Self::Substring {
                value,
                start,
                length,
            } => {
                let value = value.evaluate(context, row)?;
                let prepared = if context.preparing_constants {
                    Some((
                        start.evaluate(context, row)?,
                        length.evaluate(context, row)?,
                    ))
                } else {
                    None
                };
                let units = match value {
                    Some(QueryValue::String(units)) => units,
                    None => return Ok(None),
                    _ => {
                        return Err(DataTableQueryError::Filter(
                            "SUBSTRING requires a string expression".into(),
                        ));
                    }
                };
                let (start_value, length_value) = match prepared {
                    Some((start, length)) => (start, Some(length)),
                    None => (start.evaluate(context, row)?, None),
                };
                let start = match start_value {
                    Some(QueryValue::Int(start, _)) => {
                        Some(i32::try_from(start).map_err(|_| arithmetic_overflow())?)
                    }
                    Some(QueryValue::String(_)) => None,
                    None => return Ok(None),
                    _ => {
                        return Err(DataTableQueryError::Filter(
                            "invalid SUBSTRING start".into(),
                        ));
                    }
                };
                let length = match match length_value {
                    Some(value) => value,
                    None => length.evaluate(context, row)?,
                } {
                    Some(QueryValue::Int(length, _)) => {
                        i32::try_from(length).map_err(|_| arithmetic_overflow())?
                    }
                    None => return Ok(None),
                    _ => {
                        return Err(DataTableQueryError::Filter(
                            "invalid SUBSTRING length".into(),
                        ));
                    }
                };
                let start = start
                    .ok_or_else(|| DataTableQueryError::Filter("invalid SUBSTRING start".into()))?
                    .wrapping_sub(1);
                let start = usize::try_from(start).map_err(|_| {
                    DataTableQueryError::Filter("SUBSTRING start must be positive".into())
                })?;
                let length = usize::try_from(length).map_err(|_| {
                    DataTableQueryError::Filter("SUBSTRING length must not be negative".into())
                })?;
                if length == 0 {
                    Some(QueryValue::String(Vec::new()))
                } else if start > units.len() {
                    None
                } else if start
                    .checked_add(length)
                    .is_none_or(|end| end > i32::MAX as usize)
                {
                    return Err(DataTableQueryError::Filter(
                        "invalid SUBSTRING length".into(),
                    ));
                } else {
                    Some(QueryValue::String(
                        units[start..start.saturating_add(length).min(units.len())].to_vec(),
                    ))
                }
            }
            Self::IsNull(value, replacement) => {
                let value = value.evaluate(context, row)?;
                let replacement = replacement.evaluate(context, row)?;
                value.or(replacement)
            }
            Self::Convert { value, kind } => value
                .evaluate(context, row)?
                .map(|value| convert_value(value, *kind, &context.table.timezone))
                .transpose()?,
            Self::Positive(value) => value
                .evaluate(context, row)?
                .map(|value| match value {
                    QueryValue::Int(_, _)
                    | QueryValue::Single(_)
                    | QueryValue::Float(_)
                    | QueryValue::Decimal(_) => Ok(value),
                    _ => Err(DataTableQueryError::Filter(
                        "unary plus requires a numeric expression".into(),
                    )),
                })
                .transpose()?,
            Self::Negate(value) => value
                .evaluate(context, row)?
                .map(|value| match value {
                    QueryValue::Int(value, kind) => {
                        let (value, kind) = match kind {
                            IntKind::I8 | IntKind::U8 | IntKind::I16 => (-value, IntKind::I32),
                            IntKind::I32 => {
                                (i64::from((value as i32).wrapping_neg()), IntKind::I32)
                            }
                            IntKind::I64 => (value.wrapping_neg(), IntKind::I64),
                        };
                        Ok(QueryValue::Int(value, kind))
                    }
                    QueryValue::Single(value) => Ok(QueryValue::Single(-value)),
                    QueryValue::Float(value) => Ok(QueryValue::Float(-value)),
                    QueryValue::Decimal(value) => value
                        .checked_neg()
                        .map(QueryValue::Decimal)
                        .ok_or_else(arithmetic_overflow),
                    _ => Err(DataTableQueryError::Filter(
                        "unary minus requires a numeric expression".into(),
                    )),
                })
                .transpose()?,
            Self::Binary {
                left,
                operation,
                right,
            } => left
                .evaluate(context, row)?
                .zip(right.evaluate(context, row)?)
                .map(|(left, right)| {
                    evaluate_binary(left, *operation, right, &context.table.timezone)
                })
                .transpose()?,
            Self::Iif {
                condition,
                when_true,
                when_false,
            } => {
                let condition = condition.matches(context, row)?.unwrap_or(false);
                let unselected = if condition { when_false } else { when_true };
                if unselected.is_constant() {
                    unselected.evaluate(context, row)?;
                }
                if condition {
                    when_true.evaluate(context, row)?
                } else {
                    when_false.evaluate(context, row)?
                }
            }
            Self::Aggregate { operation, column } => context.aggregate(*operation, *column)?,
        })
    }
}

fn arithmetic_overflow() -> DataTableQueryError {
    DataTableQueryError::Filter("DataTable arithmetic overflow".into())
}

fn merge_scalar_kinds(left: ScalarKind, right: ScalarKind) -> Option<ScalarKind> {
    Some(if left == right { left } else { ScalarKind::Any })
}

fn evaluate_binary(
    left: QueryValue,
    operation: ScalarOperation,
    right: QueryValue,
    timezone: &str,
) -> Result<QueryValue, DataTableQueryError> {
    match (left, operation, right) {
        (QueryValue::String(mut left), ScalarOperation::Add, QueryValue::String(right)) => {
            left.extend(right);
            Ok(QueryValue::String(left))
        }
        (QueryValue::String(mut left), ScalarOperation::Add, right) => {
            let QueryValue::String(right) = convert_value(right, ConvertKind::String, timezone)?
            else {
                unreachable!()
            };
            left.extend(right);
            Ok(QueryValue::String(left))
        }
        (left, ScalarOperation::Add, QueryValue::String(right)) => {
            let QueryValue::String(mut left) = convert_value(left, ConvertKind::String, timezone)?
            else {
                unreachable!()
            };
            left.extend(right);
            Ok(QueryValue::String(left))
        }
        (QueryValue::Int(left, _), ScalarOperation::Divide, QueryValue::Int(right, _)) => {
            Ok(QueryValue::Float(left as f64 / right as f64))
        }
        (QueryValue::Single(left), operation, QueryValue::Int(right, _)) => {
            evaluate_single(left, operation, right as f32)
        }
        (QueryValue::Int(left, _), operation, QueryValue::Single(right)) => {
            evaluate_single(left as f32, operation, right)
        }
        (QueryValue::Single(left), operation, QueryValue::Single(right)) => {
            evaluate_single(left, operation, right)
        }
        (QueryValue::Single(left), operation, QueryValue::Float(right)) => {
            evaluate_float(f64::from(left), operation, right)
        }
        (QueryValue::Float(left), operation, QueryValue::Single(right)) => {
            evaluate_float(left, operation, f64::from(right))
        }
        (QueryValue::Single(left), operation, QueryValue::Decimal(right)) => evaluate_single(
            left,
            operation,
            decimal_to_single(right).ok_or_else(arithmetic_overflow)?,
        ),
        (QueryValue::Decimal(left), operation, QueryValue::Single(right)) => evaluate_single(
            decimal_to_single(left).ok_or_else(arithmetic_overflow)?,
            operation,
            right,
        ),
        (QueryValue::Float(left), operation, QueryValue::Int(right, _)) => {
            evaluate_float(left, operation, right as f64)
        }
        (QueryValue::Int(left, _), operation, QueryValue::Float(right)) => {
            evaluate_float(left as f64, operation, right)
        }
        (QueryValue::Float(left), operation, QueryValue::Float(right)) => {
            evaluate_float(left, operation, right)
        }
        (QueryValue::Decimal(left), operation, QueryValue::Float(right)) => evaluate_float(
            left.to_string()
                .parse()
                .map_err(|_| arithmetic_overflow())?,
            operation,
            right,
        ),
        (QueryValue::Float(left), operation, QueryValue::Decimal(right)) => evaluate_float(
            left,
            operation,
            right
                .to_string()
                .parse()
                .map_err(|_| arithmetic_overflow())?,
        ),
        (QueryValue::Decimal(left), operation, QueryValue::Int(right, _)) => evaluate_binary(
            QueryValue::Decimal(left),
            operation,
            QueryValue::Decimal(DecimalValue::new(i128::from(right), 0).unwrap()),
            timezone,
        ),
        (QueryValue::Int(left, _), operation, QueryValue::Decimal(right)) => evaluate_binary(
            QueryValue::Decimal(DecimalValue::new(i128::from(left), 0).unwrap()),
            operation,
            QueryValue::Decimal(right),
            timezone,
        ),
        (QueryValue::Int(left, left_kind), operation, QueryValue::Int(right, right_kind)) => {
            let kind = left_kind.promote(right_kind);
            let value = match operation {
                ScalarOperation::Add => left.checked_add(right),
                ScalarOperation::Subtract => left.checked_sub(right),
                ScalarOperation::Multiply => left.checked_mul(right),
                ScalarOperation::Divide if right == 0 => {
                    return Err(DataTableQueryError::Filter(
                        "DataTable division by zero".into(),
                    ));
                }
                ScalarOperation::Divide => left.checked_div(right),
                ScalarOperation::Modulo if right == 0 => {
                    return Err(DataTableQueryError::Filter(
                        "DataTable remainder by zero".into(),
                    ));
                }
                ScalarOperation::Modulo => left.checked_rem(right),
            };
            value
                .filter(|value| kind.contains(*value))
                .map(|value| QueryValue::Int(value, kind))
                .ok_or_else(arithmetic_overflow)
        }
        (QueryValue::Decimal(left), operation, QueryValue::Decimal(right)) => {
            let value = match operation {
                ScalarOperation::Add => left.checked_add(right),
                ScalarOperation::Subtract => left.checked_sub(right),
                ScalarOperation::Multiply => left.checked_mul(right),
                ScalarOperation::Divide => left.checked_div(right),
                ScalarOperation::Modulo => {
                    return Err(DataTableQueryError::Filter(
                        "DataTable modulo requires integer operands".into(),
                    ));
                }
            };
            value
                .map(QueryValue::Decimal)
                .ok_or_else(arithmetic_overflow)
        }
        _ => Err(DataTableQueryError::Filter(
            "arithmetic operands have incompatible types".into(),
        )),
    }
}

fn evaluate_float(
    left: f64,
    operation: ScalarOperation,
    right: f64,
) -> Result<QueryValue, DataTableQueryError> {
    let value = match operation {
        ScalarOperation::Add => left + right,
        ScalarOperation::Subtract => left - right,
        ScalarOperation::Multiply => left * right,
        ScalarOperation::Divide => left / right,
        ScalarOperation::Modulo => {
            return Err(DataTableQueryError::Filter(
                "DataTable modulo requires integer operands".into(),
            ));
        }
    };
    Ok(QueryValue::Float(value))
}

fn evaluate_single(
    left: f32,
    operation: ScalarOperation,
    right: f32,
) -> Result<QueryValue, DataTableQueryError> {
    let value = match operation {
        ScalarOperation::Add => left + right,
        ScalarOperation::Subtract => left - right,
        ScalarOperation::Multiply => left * right,
        ScalarOperation::Divide => left / right,
        ScalarOperation::Modulo => {
            return Err(DataTableQueryError::Filter(
                "DataTable modulo requires integer operands".into(),
            ));
        }
    };
    Ok(QueryValue::Single(value))
}

fn evaluate_aggregate(
    table: &DataTable,
    operation: AggregateOperation,
    column: usize,
) -> Result<Option<DataValue>, DataTableQueryError> {
    let values = table
        .rows
        .iter()
        .filter_map(|row| row.values.get(column).and_then(Option::as_ref));
    match operation {
        AggregateOperation::Count => Ok(Some(DataValue::Int(values.count() as i64))),
        AggregateOperation::Sum | AggregateOperation::Average => {
            let average = operation == AggregateOperation::Average;
            match table.columns[column].kind {
                DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64 => {
                    if average {
                        let mut count = 0_i64;
                        let mut sum = 0_i128;
                        for value in table
                            .rows
                            .iter()
                            .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                        {
                            let DataValue::Int(value) = value else {
                                unreachable!("numeric aggregate type is checked while parsing");
                            };
                            count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                            sum = sum
                                .checked_add(i128::from(*value))
                                .ok_or_else(arithmetic_overflow)?;
                        }
                        if count == 0 {
                            return Ok(None);
                        }
                        Ok(Some(DataValue::Int(
                            i64::try_from(sum / i128::from(count))
                                .map_err(|_| arithmetic_overflow())?,
                        )))
                    } else {
                        let mut count = 0_i64;
                        let mut sum = 0_i64;
                        for value in table
                            .rows
                            .iter()
                            .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                        {
                            let DataValue::Int(value) = value else {
                                unreachable!("numeric aggregate type is checked while parsing");
                            };
                            count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                            sum = sum.checked_add(*value).ok_or_else(arithmetic_overflow)?;
                        }
                        if count == 0 {
                            return Ok(None);
                        }
                        Ok(Some(DataValue::Int(sum)))
                    }
                }
                DataKind::Single => {
                    let mut count = 0_i64;
                    let value = if average {
                        let mut sum = 0_f64;
                        for value in table
                            .rows
                            .iter()
                            .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                        {
                            let DataValue::Single(value) = value else {
                                unreachable!("numeric aggregate type is checked while parsing");
                            };
                            count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                            sum += f64::from(value.get());
                        }
                        if count == 0 {
                            return Ok(None);
                        }
                        (sum / count as f64) as f32
                    } else {
                        let mut sum = 0_f32;
                        for value in table
                            .rows
                            .iter()
                            .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                        {
                            let DataValue::Single(value) = value else {
                                unreachable!("numeric aggregate type is checked while parsing");
                            };
                            count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                            sum += value.get();
                        }
                        sum
                    };
                    if count == 0 {
                        return Ok(None);
                    }
                    Ok(Some(DataValue::Single(Float32Value::new(value))))
                }
                DataKind::Double => {
                    let mut count = 0_i64;
                    let mut sum = 0_f64;
                    for value in table
                        .rows
                        .iter()
                        .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                    {
                        let DataValue::Double(value) = value else {
                            unreachable!("numeric aggregate type is checked while parsing");
                        };
                        count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                        sum += value.get();
                    }
                    if count == 0 {
                        return Ok(None);
                    }
                    let value = if average { sum / count as f64 } else { sum };
                    Ok(Some(DataValue::Double(Float64Value::new(value))))
                }
                DataKind::Decimal => {
                    let mut count = 0_i64;
                    let mut sum = DecimalValue::new(0, 0).expect("zero is a valid decimal");
                    for value in table
                        .rows
                        .iter()
                        .filter_map(|row| row.values.get(column).and_then(Option::as_ref))
                    {
                        let DataValue::Decimal(value) = value else {
                            unreachable!("numeric aggregate type is checked while parsing");
                        };
                        count = count.checked_add(1).ok_or_else(arithmetic_overflow)?;
                        sum = sum.checked_add(*value).ok_or_else(arithmetic_overflow)?;
                    }
                    if count == 0 {
                        return Ok(None);
                    }
                    let value = if average {
                        sum.checked_div(
                            DecimalValue::new(i128::from(count), 0)
                                .expect("row count is a valid decimal"),
                        )
                        .ok_or_else(arithmetic_overflow)?
                    } else {
                        sum
                    };
                    Ok(Some(DataValue::Decimal(value)))
                }
                _ => unreachable!("numeric aggregate type is checked while parsing"),
            }
        }
        AggregateOperation::Min | AggregateOperation::Max => {
            let mut selected: Option<&DataValue> = None;
            for value in values {
                if operation == AggregateOperation::Max && value_is_nan(value) {
                    selected = Some(value);
                    continue;
                }
                if selected.is_some_and(value_is_nan) {
                    continue;
                }
                let replace = if let Some(current) = selected {
                    let order = compare_values(
                        &query_value(value),
                        &query_value(current),
                        table.case_sensitive,
                    )?
                    .expect("aggregate column values have one type");
                    if operation == AggregateOperation::Min {
                        order == Ordering::Less
                    } else {
                        order == Ordering::Greater
                    }
                } else {
                    true
                };
                if replace {
                    selected = Some(value);
                }
            }
            Ok(selected.cloned())
        }
    }
}

fn value_is_nan(value: &DataValue) -> bool {
    match value {
        DataValue::Single(value) => value.get().is_nan(),
        DataValue::Double(value) => value.get().is_nan(),
        DataValue::Int(_)
        | DataValue::String(_)
        | DataValue::Boolean(_)
        | DataValue::Decimal(_)
        | DataValue::DateTime(_) => false,
    }
}

fn convert_value(
    value: QueryValue,
    kind: ConvertKind,
    timezone: &str,
) -> Result<QueryValue, DataTableQueryError> {
    let error = || DataTableQueryError::Filter("CONVERT value cannot be converted".into());
    match kind {
        ConvertKind::String => Ok(QueryValue::String(match value {
            QueryValue::Int(value, _) => value.to_string().encode_utf16().collect(),
            QueryValue::Boolean(value) => {
                if value {
                    "True".encode_utf16().collect()
                } else {
                    "False".encode_utf16().collect()
                }
            }
            QueryValue::String(value) => return Ok(QueryValue::String(value)),
            QueryValue::Single(value) => crate::data_table::format_single(value)
                .encode_utf16()
                .collect(),
            QueryValue::Float(value) => crate::data_table::format_double(value)
                .encode_utf16()
                .collect(),
            QueryValue::Decimal(value) => value.to_string().encode_utf16().collect(),
            QueryValue::DateTime(value) => value
                .to_dotnet_string()
                .ok_or_else(error)?
                .encode_utf16()
                .collect(),
        })),
        ConvertKind::Integer { minimum, maximum } => {
            let value = match value {
                QueryValue::Int(value, _) => value,
                QueryValue::Boolean(value) => i64::from(value),
                QueryValue::Single(value) => {
                    round_to_even_i64(f64::from(value)).ok_or_else(error)?
                }
                QueryValue::Float(value) => round_to_even_i64(value).ok_or_else(error)?,
                QueryValue::String(value) => {
                    query_string(&value)?.trim().parse().map_err(|_| error())?
                }
                QueryValue::Decimal(value) => {
                    round_decimal_to_i64(&value.to_string()).ok_or_else(error)?
                }
                QueryValue::DateTime(_) => return Err(error()),
            };
            if !(minimum..=maximum).contains(&value) {
                return Err(error());
            }
            Ok(QueryValue::Int(
                value,
                match (minimum, maximum) {
                    (0, 255) => IntKind::U8,
                    (-128, 127) => IntKind::I8,
                    (-32768, 32767) => IntKind::I16,
                    (-2147483648, 2147483647) => IntKind::I32,
                    _ => IntKind::I64,
                },
            ))
        }
        ConvertKind::Single => match value {
            QueryValue::Int(value, _) => Ok(QueryValue::Single(value as f32)),
            QueryValue::Boolean(value) => Ok(QueryValue::Single(f32::from(u8::from(value)))),
            QueryValue::Single(value) => Ok(QueryValue::Single(value)),
            QueryValue::Float(value) => Ok(QueryValue::Single(value as f32)),
            QueryValue::String(value) => parse_comparison_float(&value, true)?
                .map(|value| QueryValue::Single(value as f32))
                .ok_or_else(error),
            QueryValue::Decimal(value) => decimal_to_single(value)
                .map(QueryValue::Single)
                .ok_or_else(error),
            QueryValue::DateTime(_) => Err(error()),
        },
        ConvertKind::Double => match value {
            QueryValue::Int(value, _) => Ok(QueryValue::Float(value as f64)),
            QueryValue::Boolean(value) => Ok(QueryValue::Float(f64::from(u8::from(value)))),
            QueryValue::Single(value) => Ok(QueryValue::Float(f64::from(value))),
            QueryValue::Float(value) => Ok(QueryValue::Float(value)),
            QueryValue::String(value) => parse_comparison_float(&value, false)?
                .map(QueryValue::Float)
                .ok_or_else(error),
            QueryValue::Decimal(value) => value
                .to_string()
                .parse::<f64>()
                .ok()
                .map(QueryValue::Float)
                .ok_or_else(error),
            QueryValue::DateTime(_) => Err(error()),
        },
        ConvertKind::Boolean => match value {
            QueryValue::Boolean(value) => Ok(QueryValue::Boolean(value)),
            QueryValue::Int(value, _) => Ok(QueryValue::Boolean(value != 0)),
            QueryValue::Single(value) => Ok(QueryValue::Boolean(value != 0.0)),
            QueryValue::Float(value) => Ok(QueryValue::Boolean(value != 0.0)),
            QueryValue::Decimal(value) => Ok(QueryValue::Boolean(!value.is_zero())),
            QueryValue::String(value) => {
                let value = query_string(&value)?;
                match value.trim() {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => parse_boolean_word(&value),
                }
                .map(QueryValue::Boolean)
                .ok_or_else(error)
            }
            _ => Err(error()),
        },
        ConvertKind::Decimal => match value {
            QueryValue::Int(value, _) => DecimalValue::new(i128::from(value), 0),
            QueryValue::Boolean(value) => DecimalValue::new(i128::from(value), 0),
            QueryValue::String(value) => DecimalValue::parse(&query_string(&value)?),
            QueryValue::Single(value) => DecimalValue::from_binary_float(f64::from(value), true),
            QueryValue::Decimal(value) => Some(value),
            QueryValue::Float(value) => DecimalValue::from_binary_float(value, false),
            QueryValue::DateTime(_) => None,
        }
        .map(QueryValue::Decimal)
        .ok_or_else(error),
        ConvertKind::DateTime => match value {
            QueryValue::String(value) => {
                DateTimeValue::parse_with_timezone(&query_string(&value)?, timezone)
            }
            QueryValue::DateTime(value) => Some(value),
            QueryValue::Int(_, _)
            | QueryValue::Boolean(_)
            | QueryValue::Single(_)
            | QueryValue::Float(_)
            | QueryValue::Decimal(_) => None,
        }
        .map(QueryValue::DateTime)
        .ok_or_else(error),
    }
}

fn round_to_even_i64(value: f64) -> Option<i64> {
    if !value.is_finite() || value < -((1u64 << 63) as f64) || value >= (1u64 << 63) as f64 {
        return None;
    }
    let truncated = value.trunc();
    let fraction = (value - truncated).abs();
    let rounded = if fraction < 0.5 {
        truncated
    } else if fraction > 0.5 {
        truncated + value.signum()
    } else if (truncated as i128) % 2 == 0 {
        truncated
    } else {
        truncated + value.signum()
    };
    (rounded >= -((1u64 << 63) as f64) && rounded < (1u64 << 63) as f64).then_some(rounded as i64)
}

fn round_decimal_to_i64(value: &str) -> Option<i64> {
    let value = value.trim();
    let negative = value.starts_with('-');
    let value = value
        .strip_prefix('-')
        .or_else(|| value.strip_prefix('+'))
        .unwrap_or(value);
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let mut magnitude = whole.parse::<i128>().ok()?;
    let first = fraction.as_bytes().first().copied().unwrap_or(b'0');
    let above_half =
        first > b'5' || first == b'5' && fraction.as_bytes()[1..].iter().any(|byte| *byte != b'0');
    if above_half || first == b'5' && magnitude % 2 != 0 {
        magnitude = magnitude.checked_add(1)?;
    }
    let signed = if negative {
        magnitude.checked_neg()?
    } else {
        magnitude
    };
    i64::try_from(signed).ok()
}

fn binary_kind(
    left: ScalarKind,
    operation: ScalarOperation,
    right: ScalarKind,
) -> Option<ScalarKind> {
    if left == ScalarKind::Null {
        return Some(right);
    }
    if right == ScalarKind::Null {
        return Some(left);
    }
    if operation == ScalarOperation::Modulo
        && left != ScalarKind::Any
        && right != ScalarKind::Any
        && (left != ScalarKind::Integer || right != ScalarKind::Integer)
    {
        return None;
    }
    match (left, operation, right) {
        (ScalarKind::Integer, ScalarOperation::Divide, ScalarKind::Integer) => {
            Some(ScalarKind::Float)
        }
        (ScalarKind::Integer, ScalarOperation::Modulo, ScalarKind::Integer) => {
            Some(ScalarKind::Integer)
        }
        (ScalarKind::Integer, _, ScalarKind::Integer) => Some(ScalarKind::Integer),
        (ScalarKind::Float, _, ScalarKind::Integer | ScalarKind::Float | ScalarKind::Decimal)
        | (ScalarKind::Integer | ScalarKind::Decimal, _, ScalarKind::Float) => {
            Some(ScalarKind::Float)
        }
        (ScalarKind::Decimal, _, ScalarKind::Decimal | ScalarKind::Integer)
        | (ScalarKind::Integer, _, ScalarKind::Decimal) => Some(ScalarKind::Decimal),
        (
            ScalarKind::String,
            ScalarOperation::Add,
            ScalarKind::String
            | ScalarKind::Integer
            | ScalarKind::Float
            | ScalarKind::Decimal
            | ScalarKind::Boolean,
        )
        | (
            ScalarKind::Integer | ScalarKind::Float | ScalarKind::Decimal | ScalarKind::Boolean,
            ScalarOperation::Add,
            ScalarKind::String,
        ) => Some(ScalarKind::String),
        (ScalarKind::Any, _, _) | (_, _, ScalarKind::Any) => Some(ScalarKind::Any),
        _ => None,
    }
}

struct FilterParser<'a> {
    table: &'a DataTable,
    tokens: Vec<Token>,
    position: usize,
}

impl<'a> FilterParser<'a> {
    fn new(table: &'a DataTable, source: &str) -> Self {
        Self {
            table,
            tokens: tokenize(source),
            position: 0,
        }
    }

    fn parse(mut self) -> Result<Predicate, DataTableQueryError> {
        if self.tokens.len() > MAX_DATA_TABLE_QUERY_TOKENS {
            return Err(self.error("DataTable filter has too many tokens"));
        }
        validate_token_nesting(&self.tokens).map_err(|message| self.error(message))?;
        let value = self.parse_or()?;
        if self.peek() != &Token::End {
            return Err(self.error("unexpected trailing filter token"));
        }
        Ok(value)
    }

    fn parse_or(&mut self) -> Result<Predicate, DataTableQueryError> {
        let mut value = self.parse_and()?;
        let mut depth = 0;
        while self.consume(&Token::Or) {
            depth += 1;
            if depth > MAX_DATA_TABLE_QUERY_NESTING {
                return Err(self.error("DataTable filter nesting exceeds the query limit"));
            }
            value = Predicate::Or(Box::new(value), Box::new(self.parse_and()?));
        }
        Ok(value)
    }

    fn parse_and(&mut self) -> Result<Predicate, DataTableQueryError> {
        let mut value = self.parse_not()?;
        let mut depth = 0;
        while self.consume(&Token::And) {
            depth += 1;
            if depth > MAX_DATA_TABLE_QUERY_NESTING {
                return Err(self.error("DataTable filter nesting exceeds the query limit"));
            }
            value = Predicate::And(Box::new(value), Box::new(self.parse_not()?));
        }
        Ok(value)
    }

    fn parse_not(&mut self) -> Result<Predicate, DataTableQueryError> {
        if self.consume(&Token::Not) {
            return Ok(Predicate::Not(Box::new(self.parse_not()?)));
        }
        if self.peek() == &Token::LeftParen {
            let position = self.position;
            self.position += 1;
            if let Ok(value) = self.parse_or()
                && self.consume(&Token::RightParen)
            {
                return Ok(value);
            }
            self.position = position;
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Predicate, DataTableQueryError> {
        let (left, left_kind) = self.parse_scalar()?;
        if self.consume(&Token::Is) {
            let negated = self.consume(&Token::Not);
            self.expect(Token::Null)?;
            return Ok(Predicate::Null {
                value: left,
                negated,
            });
        }
        let negated = self.consume(&Token::Not);
        if self.consume(&Token::Like) {
            if left_kind != ScalarKind::String {
                return Err(self.error("LIKE requires a string column"));
            }
            let Token::String(pattern) = self.next().clone() else {
                return Err(self.error("LIKE requires a string pattern"));
            };
            return Ok(Predicate::Like {
                value: left,
                pattern,
                negated,
            });
        }
        if self.consume(&Token::In) {
            self.expect(Token::LeftParen)?;
            let mut choices = Vec::new();
            loop {
                let (choice, kind) = self.parse_scalar()?;
                if kind != ScalarKind::Null
                    && left_kind != ScalarKind::Null
                    && kind != left_kind
                    && !compatible_kinds(left_kind, kind)
                {
                    return Err(self.error("IN values must match the expression type"));
                }
                choices.push(choice);
                if !self.consume(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::RightParen)?;
            return Ok(Predicate::In {
                value: left,
                choices,
                negated,
            });
        }
        if negated {
            return Err(
                self.error("NOT must be followed by LIKE or IN, or used before a predicate")
            );
        }
        let operation = match self.next() {
            Token::Equal => Compare::Equal,
            Token::NotEqual => Compare::NotEqual,
            Token::Less => Compare::Less,
            Token::LessEqual => Compare::LessEqual,
            Token::Greater => Compare::Greater,
            Token::GreaterEqual => Compare::GreaterEqual,
            _ => return Err(self.error("filter column requires a comparison operator")),
        };
        let (right, right_kind) = self.parse_scalar()?;
        if left_kind != ScalarKind::Null
            && right_kind != ScalarKind::Null
            && left_kind != right_kind
            && !compatible_kinds(left_kind, right_kind)
        {
            return Err(self.error("comparison literal type does not match the column"));
        }
        Ok(Predicate::Compare {
            left,
            operation,
            right,
        })
    }

    fn parse_scalar(&mut self) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        self.parse_additive()
    }

    fn parse_additive(&mut self) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        let (mut value, mut kind) = self.parse_multiplicative()?;
        let mut depth = 0;
        loop {
            let operation = if self.consume(&Token::Plus) {
                ScalarOperation::Add
            } else if self.consume(&Token::Minus) {
                ScalarOperation::Subtract
            } else {
                break;
            };
            depth += 1;
            if depth > MAX_DATA_TABLE_QUERY_NESTING {
                return Err(self.error("DataTable filter nesting exceeds the query limit"));
            }
            let (right, right_kind) = self.parse_multiplicative()?;
            kind = binary_kind(kind, operation, right_kind)
                .ok_or_else(|| self.error("arithmetic operands have incompatible types"))?;
            value = ScalarExpr::Binary {
                left: Box::new(value),
                operation,
                right: Box::new(right),
            };
        }
        Ok((value, kind))
    }

    fn parse_multiplicative(&mut self) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        let (mut value, mut kind) = self.parse_unary()?;
        let mut depth = 0;
        loop {
            let operation = if self.consume(&Token::Multiply) {
                ScalarOperation::Multiply
            } else if self.consume(&Token::Divide) {
                ScalarOperation::Divide
            } else if self.consume(&Token::Modulo) {
                ScalarOperation::Modulo
            } else {
                break;
            };
            depth += 1;
            if depth > MAX_DATA_TABLE_QUERY_NESTING {
                return Err(self.error("DataTable filter nesting exceeds the query limit"));
            }
            let (right, right_kind) = self.parse_unary()?;
            kind = binary_kind(kind, operation, right_kind)
                .ok_or_else(|| self.error("arithmetic operands have incompatible types"))?;
            value = ScalarExpr::Binary {
                left: Box::new(value),
                operation,
                right: Box::new(right),
            };
        }
        Ok((value, kind))
    }

    fn parse_unary(&mut self) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        if self.consume(&Token::Plus) {
            let (value, kind) = self.parse_unary()?;
            if !matches!(
                kind,
                ScalarKind::Integer
                    | ScalarKind::Float
                    | ScalarKind::Decimal
                    | ScalarKind::Null
                    | ScalarKind::Any
            ) {
                return Err(self.error("unary plus requires a numeric expression"));
            }
            return Ok((ScalarExpr::Positive(Box::new(value)), kind));
        }
        if self.consume(&Token::Minus) {
            let (value, kind) = self.parse_unary()?;
            if !matches!(
                kind,
                ScalarKind::Integer
                    | ScalarKind::Float
                    | ScalarKind::Decimal
                    | ScalarKind::Null
                    | ScalarKind::Any
            ) {
                return Err(self.error("unary minus requires a numeric expression"));
            }
            return Ok((ScalarExpr::Negate(Box::new(value)), kind));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        match self.next().clone() {
            Token::Integer(value) => Ok((
                ScalarExpr::Value(Some(DataValue::Int(value))),
                ScalarKind::Integer,
            )),
            Token::Decimal(value) => Ok((
                ScalarExpr::Value(Some(DataValue::Decimal(value))),
                ScalarKind::Decimal,
            )),
            Token::Float(value) => Ok((
                ScalarExpr::Value(Some(DataValue::Double(value))),
                ScalarKind::Float,
            )),
            Token::InvalidInteger(value) => {
                Err(self.error(&format!("integer literal {value} is out of range")))
            }
            Token::InvalidNumber(value) => {
                Err(self.error(&format!("numeric literal {value} is invalid")))
            }
            Token::Invalid(message) => Err(self.error(&message)),
            Token::String(value) => Ok((
                ScalarExpr::Value(Some(DataValue::String(EraString::from(value)))),
                ScalarKind::String,
            )),
            Token::Null => Ok((ScalarExpr::Value(None), ScalarKind::Null)),
            Token::Identifier(value) if value.eq_ignore_ascii_case("TRUE") => Ok((
                ScalarExpr::Value(Some(DataValue::Boolean(true))),
                ScalarKind::Boolean,
            )),
            Token::Identifier(value) if value.eq_ignore_ascii_case("FALSE") => Ok((
                ScalarExpr::Value(Some(DataValue::Boolean(false))),
                ScalarKind::Boolean,
            )),
            Token::Identifier(name) if self.consume(&Token::LeftParen) => {
                self.parse_function(&name)
            }
            Token::LeftParen => {
                let value = self.parse_scalar()?;
                self.expect(Token::RightParen)?;
                Ok(value)
            }
            Token::Identifier(name) | Token::QuotedIdentifier(name) => {
                let column = self
                    .table
                    .column_index(&name)
                    .ok_or_else(|| self.error(&format!("unknown filter column {name}")))?;
                let kind = match self.table.columns[column].kind {
                    DataKind::String => ScalarKind::String,
                    DataKind::Boolean => ScalarKind::Boolean,
                    DataKind::Single | DataKind::Double => ScalarKind::Float,
                    DataKind::Decimal => ScalarKind::Decimal,
                    DataKind::DateTime => ScalarKind::DateTime,
                    DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64 => {
                        ScalarKind::Integer
                    }
                };
                Ok((ScalarExpr::Column(column), kind))
            }
            _ => Err(self.error("comparison requires a column, function, or literal")),
        }
    }

    fn parse_function(
        &mut self,
        name: &str,
    ) -> Result<(ScalarExpr, ScalarKind), DataTableQueryError> {
        let name = name.to_ascii_uppercase();
        match name.as_str() {
            "COUNT" | "SUM" | "AVG" | "MIN" | "MAX" => {
                let (Token::Identifier(column_name) | Token::QuotedIdentifier(column_name)) =
                    self.next().clone()
                else {
                    return Err(self.error(&format!("{name} requires a column name")));
                };
                self.expect(Token::RightParen)?;
                let column = self.table.column_index(&column_name).ok_or_else(|| {
                    self.error(&format!("unknown aggregate column {column_name}"))
                })?;
                let column_kind = match self.table.columns[column].kind {
                    DataKind::String => ScalarKind::String,
                    DataKind::Boolean => ScalarKind::Boolean,
                    DataKind::Single | DataKind::Double => ScalarKind::Float,
                    DataKind::Decimal => ScalarKind::Decimal,
                    DataKind::DateTime => ScalarKind::DateTime,
                    DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64 => {
                        ScalarKind::Integer
                    }
                };
                let operation = match name.as_str() {
                    "COUNT" => AggregateOperation::Count,
                    "SUM" => AggregateOperation::Sum,
                    "AVG" => AggregateOperation::Average,
                    "MIN" => AggregateOperation::Min,
                    "MAX" => AggregateOperation::Max,
                    _ => unreachable!(),
                };
                if matches!(
                    operation,
                    AggregateOperation::Sum | AggregateOperation::Average
                ) && !matches!(
                    column_kind,
                    ScalarKind::Integer | ScalarKind::Float | ScalarKind::Decimal
                ) {
                    return Err(self.error(&format!("{name} requires a numeric column")));
                }
                Ok((
                    ScalarExpr::Aggregate { operation, column },
                    if operation == AggregateOperation::Count {
                        ScalarKind::Integer
                    } else {
                        column_kind
                    },
                ))
            }
            "IIF" => {
                let condition = self.parse_or()?;
                self.expect(Token::Comma)?;
                let (when_true, true_kind) = self.parse_scalar()?;
                self.expect(Token::Comma)?;
                let (when_false, false_kind) = self.parse_scalar()?;
                self.expect(Token::RightParen)?;
                let kind = merge_scalar_kinds(true_kind, false_kind)
                    .ok_or_else(|| self.error("IIF branches must have compatible types"))?;
                Ok((
                    ScalarExpr::Iif {
                        condition: Box::new(condition),
                        when_true: Box::new(when_true),
                        when_false: Box::new(when_false),
                    },
                    kind,
                ))
            }
            "LEN" | "TRIM" => {
                let (value, kind) = self.parse_scalar()?;
                if !matches!(
                    kind,
                    ScalarKind::String | ScalarKind::Null | ScalarKind::Any
                ) {
                    return Err(self.error(&format!("{name} requires a string expression")));
                }
                self.expect(Token::RightParen)?;
                if name == "LEN" {
                    Ok((ScalarExpr::Len(Box::new(value)), ScalarKind::Integer))
                } else {
                    Ok((ScalarExpr::Trim(Box::new(value)), ScalarKind::String))
                }
            }
            "ISNULL" => {
                let (value, kind) = self.parse_scalar()?;
                self.expect(Token::Comma)?;
                let (replacement, replacement_kind) = self.parse_scalar()?;
                self.expect(Token::RightParen)?;
                Ok((
                    ScalarExpr::IsNull(Box::new(value), Box::new(replacement)),
                    merge_scalar_kinds(kind, replacement_kind).unwrap(),
                ))
            }
            "SUBSTRING" => {
                let (value, kind) = self.parse_scalar()?;
                if !matches!(
                    kind,
                    ScalarKind::String | ScalarKind::Null | ScalarKind::Any
                ) {
                    return Err(self.error("SUBSTRING requires a string expression"));
                }
                self.expect(Token::Comma)?;
                let (start, _) = self.parse_scalar()?;
                self.expect(Token::Comma)?;
                let (length, _) = self.parse_scalar()?;
                self.expect(Token::RightParen)?;
                Ok((
                    ScalarExpr::Substring {
                        value: Box::new(value),
                        start: Box::new(start),
                        length: Box::new(length),
                    },
                    ScalarKind::String,
                ))
            }
            "CONVERT" => {
                let (value, _) = self.parse_scalar()?;
                self.expect(Token::Comma)?;
                let Token::String(target) = self.next().clone() else {
                    return Err(self.error("CONVERT type must be a quoted .NET type name"));
                };
                self.expect(Token::RightParen)?;
                let (kind, result) = match target.to_ascii_uppercase().as_str() {
                    "SYSTEM.STRING" => (ConvertKind::String, ScalarKind::String),
                    "SYSTEM.SBYTE" => (
                        ConvertKind::Integer {
                            minimum: i64::from(i8::MIN),
                            maximum: i64::from(i8::MAX),
                        },
                        ScalarKind::Integer,
                    ),
                    "SYSTEM.BYTE" => (
                        ConvertKind::Integer {
                            minimum: 0,
                            maximum: i64::from(u8::MAX),
                        },
                        ScalarKind::Integer,
                    ),
                    "SYSTEM.INT16" => (
                        ConvertKind::Integer {
                            minimum: i64::from(i16::MIN),
                            maximum: i64::from(i16::MAX),
                        },
                        ScalarKind::Integer,
                    ),
                    "SYSTEM.INT32" => (
                        ConvertKind::Integer {
                            minimum: i64::from(i32::MIN),
                            maximum: i64::from(i32::MAX),
                        },
                        ScalarKind::Integer,
                    ),
                    "SYSTEM.INT64" => (
                        ConvertKind::Integer {
                            minimum: i64::MIN,
                            maximum: i64::MAX,
                        },
                        ScalarKind::Integer,
                    ),
                    "SYSTEM.SINGLE" => (ConvertKind::Single, ScalarKind::Float),
                    "SYSTEM.DOUBLE" => (ConvertKind::Double, ScalarKind::Float),
                    "SYSTEM.BOOLEAN" => (ConvertKind::Boolean, ScalarKind::Boolean),
                    "SYSTEM.DECIMAL" => (ConvertKind::Decimal, ScalarKind::Decimal),
                    "SYSTEM.DATETIME" => (ConvertKind::DateTime, ScalarKind::DateTime),
                    _ => {
                        return Err(self.error(&format!(
                            "CONVERT target {target} is not supported by DataTable values"
                        )));
                    }
                };
                Ok((
                    ScalarExpr::Convert {
                        value: Box::new(value),
                        kind,
                    },
                    result,
                ))
            }
            _ => Err(self.error(&format!("unsupported filter function {name}"))),
        }
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.position).unwrap_or(&Token::End)
    }

    fn next(&mut self) -> &Token {
        let position = self.position;
        self.position += 1;
        self.tokens.get(position).unwrap_or(&Token::End)
    }

    fn consume(&mut self, expected: &Token) -> bool {
        if self.peek() == expected {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: Token) -> Result<(), DataTableQueryError> {
        if self.consume(&expected) {
            Ok(())
        } else {
            Err(self.error(&format!("expected {expected:?}")))
        }
    }

    fn error(&self, message: &str) -> DataTableQueryError {
        DataTableQueryError::Filter(format!("{message} at filter token {}", self.position + 1))
    }
}

fn compatible_kinds(left: ScalarKind, right: ScalarKind) -> bool {
    matches!(
        (left, right),
        (ScalarKind::Any, _)
            | (_, ScalarKind::Any)
            | (
                ScalarKind::Integer | ScalarKind::Float | ScalarKind::Decimal,
                ScalarKind::Integer
                    | ScalarKind::Float
                    | ScalarKind::Decimal
                    | ScalarKind::String
                    | ScalarKind::Boolean
            )
            | (
                ScalarKind::String | ScalarKind::Boolean,
                ScalarKind::Integer | ScalarKind::Float | ScalarKind::Decimal
            )
            | (ScalarKind::Boolean, ScalarKind::String)
            | (ScalarKind::String, ScalarKind::Boolean)
            | (ScalarKind::DateTime, ScalarKind::String)
            | (ScalarKind::String, ScalarKind::DateTime)
    )
}

fn tokenize(source: &str) -> Vec<Token> {
    let chars = source.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut position = 0;
    while position < chars.len() {
        let ch = chars[position];
        if ch.is_whitespace() {
            position += 1;
            continue;
        }
        let (token, consumed) = match ch {
            '(' => (Token::LeftParen, 1),
            ')' => (Token::RightParen, 1),
            ',' => (Token::Comma, 1),
            '+' => (Token::Plus, 1),
            '-' if expects_scalar(&tokens)
                && (chars.get(position + 1).is_some_and(char::is_ascii_digit)
                    || (chars.get(position + 1) == Some(&'.')
                        && chars.get(position + 2).is_some_and(char::is_ascii_digit))) =>
            {
                scan_number(&chars, position)
            }
            '-' => (Token::Minus, 1),
            '*' => (Token::Multiply, 1),
            '/' => (Token::Divide, 1),
            '%' => (Token::Modulo, 1),
            '=' => (Token::Equal, 1),
            '&' => (Token::And, 1),
            '|' => (Token::Or, 1),
            '<' if chars.get(position + 1) == Some(&'=') => (Token::LessEqual, 2),
            '<' if chars.get(position + 1) == Some(&'>') => (Token::NotEqual, 2),
            '<' => (Token::Less, 1),
            '>' if chars.get(position + 1) == Some(&'=') => (Token::GreaterEqual, 2),
            '>' => (Token::Greater, 1),
            '!' if chars.get(position + 1) == Some(&'=') => (Token::NotEqual, 2),
            '\'' => {
                let mut value = String::new();
                let mut end = position + 1;
                let mut closed = false;
                while end < chars.len() {
                    if chars[end] == '\'' {
                        if chars.get(end + 1) == Some(&'\'') {
                            value.push('\'');
                            end += 2;
                            continue;
                        }
                        end += 1;
                        closed = true;
                        break;
                    }
                    value.push(chars[end]);
                    end += 1;
                }
                (
                    if closed {
                        Token::String(value)
                    } else {
                        Token::Invalid("unterminated string literal".into())
                    },
                    end - position,
                )
            }
            '[' => {
                let mut value = String::new();
                let mut end = position + 1;
                let mut closed = false;
                while end < chars.len() {
                    match chars[end] {
                        '\\' => match chars.get(end + 1) {
                            Some('\\') => {
                                value.push('\\');
                                end += 2;
                            }
                            Some(']') => {
                                value.push(']');
                                end += 2;
                            }
                            _ => {
                                value.push('\\');
                                end += 1;
                            }
                        },
                        ']' => {
                            end += 1;
                            closed = true;
                            break;
                        }
                        character => {
                            value.push(character);
                            end += 1;
                        }
                    }
                }
                (
                    if closed {
                        Token::QuotedIdentifier(value)
                    } else {
                        Token::Invalid("unterminated bracketed identifier".into())
                    },
                    end - position,
                )
            }
            _ if ch.is_ascii_digit()
                || (ch == '.' && chars.get(position + 1).is_some_and(char::is_ascii_digit)) =>
            {
                scan_number(&chars, position)
            }
            _ if ch == '_' || ch.is_alphabetic() => {
                let mut end = position + 1;
                while chars
                    .get(end)
                    .is_some_and(|value| *value == '_' || value.is_alphanumeric())
                {
                    end += 1;
                }
                let value = chars[position..end].iter().collect::<String>();
                let token = match value.to_ascii_uppercase().as_str() {
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "NOT" => Token::Not,
                    "LIKE" => Token::Like,
                    "IS" => Token::Is,
                    "IN" => Token::In,
                    "NULL" => Token::Null,
                    _ => Token::Identifier(value),
                };
                (token, end - position)
            }
            _ => (Token::Identifier(ch.to_string()), 1),
        };
        tokens.push(token);
        position += consumed;
    }
    tokens.push(Token::End);
    tokens
}

fn scan_number(chars: &[char], start: usize) -> (Token, usize) {
    let mut end = start;
    if matches!(chars.get(end), Some('+' | '-')) {
        end += 1;
    }
    let whole_start = end;
    while chars.get(end).is_some_and(char::is_ascii_digit) {
        end += 1;
    }
    let mut has_digits = end != whole_start;
    let mut has_decimal = false;
    if chars.get(end) == Some(&'.') {
        has_decimal = true;
        end += 1;
        let fraction_start = end;
        while chars.get(end).is_some_and(char::is_ascii_digit) {
            end += 1;
        }
        has_digits |= end != fraction_start;
    }
    let mut has_exponent = false;
    if matches!(chars.get(end), Some('e' | 'E')) {
        has_exponent = true;
        end += 1;
        if matches!(chars.get(end), Some('+' | '-')) {
            end += 1;
        }
        let exponent_start = end;
        while chars.get(end).is_some_and(char::is_ascii_digit) {
            end += 1;
        }
        if end == exponent_start {
            let raw = chars[start..end].iter().collect::<String>();
            return (Token::InvalidNumber(raw), end - start);
        }
    }
    let raw = chars[start..end].iter().collect::<String>();
    if !has_digits {
        return (Token::InvalidNumber(raw), end - start);
    }
    if has_exponent {
        return (
            raw.parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map_or_else(
                    || Token::InvalidNumber(raw.clone()),
                    |value| Token::Float(Float64Value::new(value)),
                ),
            end - start,
        );
    }
    if has_decimal {
        return (
            DecimalValue::parse(&raw)
                .map(Token::Decimal)
                .or_else(|| {
                    raw.parse::<f64>()
                        .ok()
                        .filter(|value| value.is_finite())
                        .map(|value| Token::Float(Float64Value::new(value)))
                })
                .unwrap_or_else(|| Token::InvalidNumber(raw.clone())),
            end - start,
        );
    }
    let token = if raw.parse::<i64>() == Ok(i64::MIN) {
        Token::Decimal(DecimalValue::parse(&raw).unwrap())
    } else if let Ok(value) = raw.parse::<i64>() {
        Token::Integer(value)
    } else if let Some(value) = DecimalValue::parse(&raw) {
        Token::Decimal(value)
    } else if let Some(value) = raw.parse::<f64>().ok().filter(|value| value.is_finite()) {
        Token::Float(Float64Value::new(value))
    } else {
        Token::InvalidInteger(raw)
    };
    (token, end - start)
}

fn validate_token_nesting(tokens: &[Token]) -> Result<(), &'static str> {
    let mut parentheses = 0_usize;
    let mut unary = 0_usize;
    for token in tokens {
        match token {
            Token::LeftParen => {
                parentheses = parentheses.saturating_add(1);
                if parentheses > MAX_DATA_TABLE_QUERY_NESTING {
                    return Err("DataTable filter nesting exceeds the query limit");
                }
                unary = 0;
            }
            Token::RightParen => {
                parentheses = parentheses.saturating_sub(1);
                unary = 0;
            }
            Token::Not | Token::Minus | Token::Plus => {
                unary = unary.saturating_add(1);
                if unary > MAX_DATA_TABLE_QUERY_NESTING {
                    return Err("DataTable filter unary nesting exceeds the query limit");
                }
            }
            _ => unary = 0,
        }
    }
    if parentheses != 0 {
        return Err("DataTable filter has unbalanced parentheses");
    }
    Ok(())
}

fn expects_scalar(tokens: &[Token]) -> bool {
    tokens.last().is_none_or(|token| {
        matches!(
            token,
            Token::Equal
                | Token::NotEqual
                | Token::Less
                | Token::LessEqual
                | Token::Greater
                | Token::GreaterEqual
                | Token::And
                | Token::Or
                | Token::Not
                | Token::Like
                | Token::Is
                | Token::In
                | Token::Plus
                | Token::Minus
                | Token::Multiply
                | Token::Divide
                | Token::Modulo
                | Token::Comma
                | Token::LeftParen
        )
    })
}

fn split_sort_items(source: &str) -> Result<Vec<String>, DataTableQueryError> {
    source
        .split(',')
        .map(|item| {
            if item.trim().is_empty() {
                Err(DataTableQueryError::Sort("empty sort column".into()))
            } else {
                Ok(item.to_owned())
            }
        })
        .collect()
}

fn parse_sort_name(item: &str) -> Result<(String, String), DataTableQueryError> {
    let item = item.trim_start();
    if let Some(item) = item.strip_prefix('[') {
        let Some(close) = item.rfind(']') else {
            return Err(DataTableQueryError::Sort(
                "unterminated bracketed sort column".into(),
            ));
        };
        let name = &item[..close];
        let rest = &item[close + 1..];
        if name.is_empty() {
            return Err(DataTableQueryError::Sort("empty sort column".into()));
        }
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            return Err(DataTableQueryError::Sort(
                "invalid bracketed sort column".into(),
            ));
        }
        return Ok((name.to_owned(), rest.to_owned()));
    }
    let split = item.find(char::is_whitespace).unwrap_or(item.len());
    let name = &item[..split];
    if name.is_empty() {
        return Err(DataTableQueryError::Sort("empty sort column".into()));
    }
    Ok((name.to_owned(), item[split..].to_owned()))
}

fn compare_optional(
    left: Option<&DataValue>,
    right: Option<&DataValue>,
    case_sensitive: bool,
) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => {
            compare_values(&query_value(left), &query_value(right), case_sensitive)
                .ok()
                .flatten()
                .unwrap_or(Ordering::Equal)
        }
    }
}

fn compare_values(
    left: &QueryValue,
    right: &QueryValue,
    case_sensitive: bool,
) -> Result<Option<Ordering>, DataTableQueryError> {
    Ok(match (left, right) {
        (QueryValue::Int(left, _), QueryValue::Int(right, _)) => Some(left.cmp(right)),
        (QueryValue::Boolean(left), QueryValue::Boolean(right)) => Some(left.cmp(right)),
        (QueryValue::Boolean(left), QueryValue::Int(right, _)) => Some(i64::from(*left).cmp(right)),
        (QueryValue::Int(left, _), QueryValue::Boolean(right)) => {
            Some(left.cmp(&i64::from(*right)))
        }
        (QueryValue::Int(left, _), QueryValue::Float(right)) => {
            Some(compare_float(*left as f64, *right))
        }
        (QueryValue::Int(left, _), QueryValue::Single(right)) => {
            Some(compare_float(f64::from(*left as f32), f64::from(*right)))
        }
        (QueryValue::Float(left), QueryValue::Int(right, _)) => {
            Some(compare_float(*left, *right as f64))
        }
        (QueryValue::Single(left), QueryValue::Int(right, _)) => {
            Some(compare_float(f64::from(*left), f64::from(*right as f32)))
        }
        (QueryValue::Float(left), QueryValue::Float(right)) => Some(compare_float(*left, *right)),
        (QueryValue::Single(left), QueryValue::Single(right)) => {
            Some(compare_float(f64::from(*left), f64::from(*right)))
        }
        (QueryValue::Float(left), QueryValue::Single(right)) => {
            Some(compare_float(*left, f64::from(*right)))
        }
        (QueryValue::Single(left), QueryValue::Float(right)) => {
            Some(compare_float(f64::from(*left), *right))
        }
        (QueryValue::Float(left), QueryValue::String(right)) => {
            parse_comparison_float(right, false)?.map(|right| compare_float(*left, right))
        }
        (QueryValue::String(left), QueryValue::Float(right)) => {
            parse_comparison_float(left, false)?.map(|left| compare_float(left, *right))
        }
        (QueryValue::Single(left), QueryValue::String(right)) => {
            parse_comparison_float(right, true)?.map(|right| compare_float(f64::from(*left), right))
        }
        (QueryValue::String(left), QueryValue::Single(right)) => {
            parse_comparison_float(left, true)?.map(|left| compare_float(left, f64::from(*right)))
        }
        (QueryValue::Boolean(left), QueryValue::Float(right)) => {
            Some(compare_float(f64::from(u8::from(*left)), *right))
        }
        (QueryValue::Float(left), QueryValue::Boolean(right)) => {
            Some(compare_float(*left, f64::from(u8::from(*right))))
        }
        (QueryValue::Boolean(left), QueryValue::Single(right)) => {
            Some(compare_float(f64::from(u8::from(*left)), f64::from(*right)))
        }
        (QueryValue::Single(left), QueryValue::Boolean(right)) => {
            Some(compare_float(f64::from(*left), f64::from(u8::from(*right))))
        }
        (QueryValue::Float(left), QueryValue::Decimal(right)) => right
            .to_string()
            .parse()
            .ok()
            .map(|right| compare_float(*left, right)),
        (QueryValue::Decimal(left), QueryValue::Float(right)) => left
            .to_string()
            .parse()
            .ok()
            .map(|left| compare_float(left, *right)),
        (QueryValue::Single(left), QueryValue::Decimal(right)) => {
            decimal_to_single(*right).map(|right| compare_float(f64::from(*left), f64::from(right)))
        }
        (QueryValue::Decimal(left), QueryValue::Single(right)) => {
            decimal_to_single(*left).map(|left| compare_float(f64::from(left), f64::from(*right)))
        }
        (QueryValue::Int(left, _), QueryValue::String(right)) => {
            match (
                DecimalValue::new(i128::from(*left), 0),
                parse_comparison_number(right)?,
            ) {
                (Some(left), Some(right)) => left.cmp_value(right),
                _ => None,
            }
        }
        (QueryValue::String(left), QueryValue::Int(right, _)) => {
            match (
                parse_comparison_number(left)?,
                DecimalValue::new(i128::from(*right), 0),
            ) {
                (Some(left), Some(right)) => left.cmp_value(right),
                _ => None,
            }
        }
        (QueryValue::Decimal(left), QueryValue::Int(right, _)) => {
            DecimalValue::new(i128::from(*right), 0).and_then(|right| left.cmp_value(right))
        }
        (QueryValue::Int(left, _), QueryValue::Decimal(right)) => {
            DecimalValue::new(i128::from(*left), 0).and_then(|left| left.cmp_value(*right))
        }
        (QueryValue::Decimal(left), QueryValue::String(right)) => {
            parse_comparison_number(right)?.and_then(|right| left.cmp_value(right))
        }
        (QueryValue::String(left), QueryValue::Decimal(right)) => {
            parse_comparison_number(left)?.and_then(|left| left.cmp_value(*right))
        }
        (QueryValue::String(left), QueryValue::String(right)) => {
            let left = trim_data_table_spaces_utf16(left);
            let right = trim_data_table_spaces_utf16(right);
            Some(
                match (String::from_utf16(&left), String::from_utf16(&right)) {
                    (Ok(left), Ok(right)) => compare_text(&left, &right, case_sensitive),
                    _ if case_sensitive => left.cmp(&right),
                    _ => lower_utf16(&left).cmp(&lower_utf16(&right)),
                },
            )
        }
        (QueryValue::Boolean(left), QueryValue::String(right)) => {
            let right = query_string(right)?;
            parse_boolean_word(&right).map(|right| left.cmp(&right))
        }
        (QueryValue::String(left), QueryValue::Boolean(right)) => {
            let left = query_string(left)?;
            parse_boolean_word(&left).map(|left| left.cmp(right))
        }
        (QueryValue::Boolean(left), QueryValue::Decimal(right)) => {
            DecimalValue::new(i128::from(*left), 0).and_then(|left| left.cmp_value(*right))
        }
        (QueryValue::Decimal(left), QueryValue::Boolean(right)) => {
            DecimalValue::new(i128::from(*right), 0).and_then(|right| left.cmp_value(right))
        }
        (QueryValue::Decimal(left), QueryValue::Decimal(right)) => left.cmp_value(*right),
        (QueryValue::DateTime(left), QueryValue::DateTime(right)) => {
            Some(left.ticks().cmp(&right.ticks()))
        }
        _ => None,
    })
}

fn compare_filter_values(
    left: &QueryValue,
    right: &QueryValue,
    case_sensitive: bool,
    timezone: &str,
) -> Result<Option<Ordering>, DataTableQueryError> {
    let parse = |value: &[u16]| {
        let value = query_string(value)?;
        DateTimeValue::parse_with_timezone(&value, timezone).ok_or_else(|| {
            DataTableQueryError::Filter("DataTable value cannot be converted to DateTime".into())
        })
    };
    match (left, right) {
        (QueryValue::DateTime(left), QueryValue::String(right)) => {
            Ok(Some(left.ticks().cmp(&parse(right)?.ticks())))
        }
        (QueryValue::String(left), QueryValue::DateTime(right)) => {
            Ok(Some(parse(left)?.ticks().cmp(&right.ticks())))
        }
        (left, right) => compare_values(left, right, case_sensitive),
    }
}

fn compare_float(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right)
        .unwrap_or_else(|| match (left.is_nan(), right.is_nan()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => unreachable!("partial_cmp only fails for NaN"),
        })
}

fn decimal_to_single(value: DecimalValue) -> Option<f32> {
    value
        .to_string()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
}

fn trim_data_table_spaces_utf16(value: &[u16]) -> Vec<u16> {
    let mut end = value.len();
    while end > 0 && matches!(value[end - 1], 0x0020 | 0x3000) {
        end -= 1;
    }
    value[..end].to_vec()
}

fn lower_utf16(value: &[u16]) -> Vec<u16> {
    let mut output = Vec::with_capacity(value.len());
    for character in char::decode_utf16(value.iter().copied()) {
        match character {
            Ok(character) => {
                for lower in character.to_lowercase() {
                    output.extend_from_slice(lower.encode_utf16(&mut [0; 2]));
                }
            }
            Err(error) => output.push(error.unpaired_surrogate()),
        }
    }
    output
}

fn validate_numeric_string_pair(
    left: &QueryValue,
    right: &QueryValue,
) -> Result<(), DataTableQueryError> {
    let (numeric, value) = match (left, right) {
        (
            QueryValue::Int(_, _)
            | QueryValue::Decimal(_)
            | QueryValue::Single(_)
            | QueryValue::Float(_),
            QueryValue::String(value),
        ) => (left, value),
        (
            QueryValue::String(value),
            QueryValue::Int(_, _)
            | QueryValue::Decimal(_)
            | QueryValue::Single(_)
            | QueryValue::Float(_),
        ) => (right, value),
        _ => return Ok(()),
    };
    let valid = match numeric {
        QueryValue::Single(_) => parse_comparison_float(value, true)?.is_some(),
        QueryValue::Float(_) => parse_comparison_float(value, false)?.is_some(),
        QueryValue::Int(_, _) | QueryValue::Decimal(_) => parse_comparison_number(value)?.is_some(),
        _ => unreachable!("numeric value is checked while matching"),
    };
    if !valid {
        return Err(DataTableQueryError::Filter(
            "DataTable value cannot be converted to number".into(),
        ));
    }
    Ok(())
}

fn validate_boolean_string_pair(
    left: &QueryValue,
    right: &QueryValue,
) -> Result<(), DataTableQueryError> {
    let value = match (left, right) {
        (QueryValue::Boolean(_), QueryValue::String(value))
        | (QueryValue::String(value), QueryValue::Boolean(_)) => Some(query_string(value)?),
        _ => None,
    };
    if value.is_some_and(|value| parse_boolean_word(&value).is_none()) {
        return Err(DataTableQueryError::Filter(
            "Boolean comparisons require a true or false string".into(),
        ));
    }
    Ok(())
}

fn uses_boolean_comparison(left: &QueryValue, right: &QueryValue) -> bool {
    matches!(
        (left, right),
        (
            QueryValue::Boolean(_),
            QueryValue::Boolean(_) | QueryValue::String(_)
        ) | (QueryValue::String(_), QueryValue::Boolean(_))
    )
}

fn parse_comparison_number(value: &[u16]) -> Result<Option<DecimalValue>, DataTableQueryError> {
    let value = query_string(value)?;
    let value = value.trim();
    Ok(DecimalValue::parse(value))
}

fn parse_comparison_float(value: &[u16], single: bool) -> Result<Option<f64>, DataTableQueryError> {
    let value = query_string(value)?;
    let value = value.trim();
    let value = normalize_comparison_float(value);
    let Some(value) = value else {
        return Ok(None);
    };
    if single {
        Ok(value.parse::<f32>().ok().map(f64::from))
    } else {
        Ok(value.parse::<f64>().ok())
    }
}

fn normalize_comparison_float(value: &str) -> Option<String> {
    for (name, normalized) in [("infinity", "inf"), ("nan", "NaN")] {
        if value.eq_ignore_ascii_case(name)
            || value
                .strip_prefix('+')
                .is_some_and(|value| value.eq_ignore_ascii_case(name))
        {
            return Some(normalized.into());
        }
        if value
            .strip_prefix('-')
            .is_some_and(|value| value.eq_ignore_ascii_case(name))
        {
            return Some(if name == "nan" {
                normalized.into()
            } else {
                format!("-{normalized}")
            });
        }
    }
    let mut output = String::with_capacity(value.len());
    let mut fraction = false;
    let mut exponent = false;
    let mut digit = false;
    let mut previous = None;
    for character in value.chars() {
        if exponent {
            if character == ',' {
                return None;
            }
            output.push(character);
            previous = Some(character);
            continue;
        }
        match character {
            ',' if !fraction && digit => {}
            ',' => return None,
            '.' if !fraction => {
                fraction = true;
                output.push(character);
            }
            'e' | 'E' if digit => {
                exponent = true;
                output.push(character);
            }
            '+' | '-' if previous.is_none_or(|previous| matches!(previous, 'e' | 'E')) => {
                output.push(character);
            }
            character if character.is_ascii_digit() => {
                digit = true;
                output.push(character);
            }
            _ => return None,
        }
        previous = Some(character);
    }
    digit.then_some(output)
}

fn query_string(value: &[u16]) -> Result<String, DataTableQueryError> {
    String::from_utf16(value).map_err(|_| {
        DataTableQueryError::Filter("DataTable query value contains invalid UTF-16".into())
    })
}

fn trim_data_table_spaces(value: &str) -> &str {
    value.trim_end_matches([' ', '\u{3000}'])
}

fn like(value: &[u16], pattern: &str, case_sensitive: bool) -> Result<bool, DataTableQueryError> {
    let value = String::from_utf16(&trim_data_table_spaces_utf16(value)).map_err(|_| {
        DataTableQueryError::Filter("DataTable query value contains invalid UTF-16".into())
    })?;
    let pattern = parse_like_pattern(trim_data_table_spaces(pattern))?;
    Ok(match (pattern.leading, pattern.trailing) {
        (true, true) => like_contains(&value, &pattern.literal, case_sensitive),
        (true, false) => like_suffix(&value, &pattern.literal, case_sensitive),
        (false, true) => like_prefix(&value, &pattern.literal, case_sensitive),
        (false, false) => compare_text(&value, &pattern.literal, case_sensitive) == Ordering::Equal,
    })
}

fn like_clusters(value: &str, case_sensitive: bool) -> Vec<(usize, usize, bool)> {
    let mut clusters = value.grapheme_indices(true).collect::<Vec<_>>();
    clusters.push((value.len(), ""));
    clusters
        .windows(2)
        .map(|pair| {
            let (start, grapheme) = pair[0];
            let end = pair[1].0;
            (
                start,
                end,
                compare_text("", grapheme, case_sensitive) == Ordering::Equal,
            )
        })
        .collect()
}

fn like_literal_nonignorable_count(literal: &str, case_sensitive: bool) -> usize {
    literal
        .nfkd()
        .collect::<String>()
        .chars()
        .filter(|character| {
            compare_text("", &character.to_string(), case_sensitive) != Ordering::Equal
        })
        .count()
}

fn like_prefix(value: &str, literal: &str, case_sensitive: bool) -> bool {
    if literal.is_empty() {
        return true;
    }
    if value.bytes().all(|byte| byte.is_ascii_graphic())
        && literal.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return value.len() >= literal.len()
            && if case_sensitive {
                value.as_bytes()[..literal.len()] == literal.as_bytes()[..]
            } else {
                value.as_bytes()[..literal.len()].eq_ignore_ascii_case(literal.as_bytes())
            };
    }
    if compare_text("", literal, case_sensitive) == Ordering::Equal {
        return true;
    }
    let nonignorable = like_literal_nonignorable_count(literal, case_sensitive);
    let mut seen = 0;
    for (_, end, ignorable) in like_clusters(value, case_sensitive) {
        if !ignorable {
            seen += 1;
        }
        if compare_text(&value[..end], literal, case_sensitive) == Ordering::Equal {
            return true;
        }
        if seen > nonignorable {
            break;
        }
    }
    false
}

fn like_suffix(value: &str, literal: &str, case_sensitive: bool) -> bool {
    if literal.is_empty() {
        return true;
    }
    if value.bytes().all(|byte| byte.is_ascii_graphic())
        && literal.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return value.len() >= literal.len()
            && if case_sensitive {
                value.as_bytes()[value.len() - literal.len()..] == literal.as_bytes()[..]
            } else {
                value.as_bytes()[value.len() - literal.len()..]
                    .eq_ignore_ascii_case(literal.as_bytes())
            };
    }
    if compare_text("", literal, case_sensitive) == Ordering::Equal {
        return true;
    }
    let nonignorable = like_literal_nonignorable_count(literal, case_sensitive);
    let clusters = like_clusters(value, case_sensitive);
    let mut seen = 0;
    for index in (0..clusters.len()).rev() {
        let (start, _, ignorable) = clusters[index];
        if !ignorable {
            seen += 1;
        }
        if compare_text(&value[start..], literal, case_sensitive) == Ordering::Equal {
            return true;
        }
        if seen > nonignorable {
            break;
        }
    }
    for (start, character) in value.char_indices() {
        if character == '\u{200d}' {
            let start = start + character.len_utf8();
            if start < value.len()
                && compare_text(&value[start..], literal, case_sensitive) == Ordering::Equal
            {
                return true;
            }
        }
    }
    false
}

fn like_contains(value: &str, literal: &str, case_sensitive: bool) -> bool {
    if literal.is_empty() {
        return true;
    }
    if value.bytes().all(|byte| byte.is_ascii_graphic())
        && literal.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return value.as_bytes().windows(literal.len()).any(|window| {
            if case_sensitive {
                window == literal.as_bytes()
            } else {
                window.eq_ignore_ascii_case(literal.as_bytes())
            }
        });
    }
    if value.chars().all(|character| {
        character.is_ascii_graphic() || character == ' ' || ('가'..='힣').contains(&character)
    }) && literal.chars().all(|character| {
        character.is_ascii_graphic() || character == ' ' || ('가'..='힣').contains(&character)
    }) {
        return if case_sensitive || !literal.bytes().any(|byte| byte.is_ascii_alphabetic()) {
            value.contains(literal)
        } else {
            value
                .to_ascii_lowercase()
                .contains(&literal.to_ascii_lowercase())
        };
    }
    if compare_text("", literal, case_sensitive) == Ordering::Equal {
        return true;
    }
    let nonignorable = like_literal_nonignorable_count(literal, case_sensitive);
    let clusters = like_clusters(value, case_sensitive);
    for start_index in 0..clusters.len() {
        if clusters[start_index].2 && start_index > 0 && clusters[start_index - 1].2 {
            continue;
        }
        let start = clusters[start_index].0;
        let mut seen = 0;
        for end_index in start_index..clusters.len() {
            let (_, end, ignorable) = clusters[end_index];
            if ignorable && end_index > start_index && clusters[end_index - 1].2 {
                continue;
            }
            if !ignorable {
                seen += 1;
            }
            if compare_text(&value[start..end], literal, case_sensitive) == Ordering::Equal {
                return true;
            }
            if seen > nonignorable {
                break;
            }
        }
    }
    false
}

struct LikePattern {
    literal: String,
    leading: bool,
    trailing: bool,
}

fn parse_like_pattern(pattern: &str) -> Result<LikePattern, DataTableQueryError> {
    let mut chars = pattern.chars();
    let mut parsed = LikePattern {
        literal: String::new(),
        leading: false,
        trailing: false,
    };
    while let Some(value) = chars.next() {
        let value = match value {
            '*' | '%' => {
                if parsed.literal.is_empty() {
                    parsed.leading = true;
                } else {
                    parsed.trailing = true;
                }
                continue;
            }
            '[' => {
                let Some(value) = chars.next() else {
                    return Err(invalid_like_pattern(pattern));
                };
                if chars.next() != Some(']') {
                    return Err(invalid_like_pattern(pattern));
                }
                value
            }
            value => value,
        };
        if parsed.trailing {
            return Err(invalid_like_pattern(pattern));
        }
        parsed.literal.push(value);
    }
    Ok(parsed)
}

fn invalid_like_pattern(pattern: &str) -> DataTableQueryError {
    DataTableQueryError::Filter(format!(
        "Error in Like operator: the string pattern '{pattern}' is invalid"
    ))
}

#[cfg(test)]
mod tests {
    use super::{DataTableQueryError, MAX_DATA_TABLE_QUERY_BYTES};
    use crate::data_table::{
        DataKind, DataTable, DataValue, DateTimeMode, DateTimeValue, DecimalValue, Float32Value,
    };
    use brera_core::EraString;

    #[test]
    fn matches_datatable_boolean_short_circuit_and_in_coercion() {
        let mut table = DataTable::new();
        table.add_column("flag".into(), DataKind::Int64, true);
        table.add_column("s".into(), DataKind::String, true);
        table.add_column("n".into(), DataKind::Int64, true);
        table
            .add_row(&[
                ("flag".into(), DataValue::Int(0)),
                ("s".into(), DataValue::String("1".into())),
            ])
            .unwrap();

        for (filter, expected) in [
            ("id > 0 OR flag = 'bad'", vec![1]),
            ("id < 0 AND flag = 'bad'", vec![]),
            ("n > 0 AND flag = 'bad'", vec![]),
            ("NOT ((n > 0) AND (id < 0))", vec![]),
            ("NOT ((n > 0) OR (id < 0))", vec![1]),
            ("s IN (1.00)", vec![]),
            ("s IN (1.0)", vec![]),
            ("s IN (1)", vec![1]),
            ("s IN (1E0)", vec![1]),
            ("s IN (1.00, 1)", vec![1]),
            ("s NOT IN (1.00)", vec![1]),
            ("s = 1.00", vec![1]),
            ("id IN ('01')", vec![1]),
            ("id IN (true)", vec![1]),
            ("s IN (true)", vec![]),
            ("CONVERT(0, 'System.Boolean') = false", vec![1]),
            ("CONVERT(1, 'System.Boolean') = 1", vec![1]),
            ("CONVERT(0, 'System.Boolean') < 1", vec![1]),
            ("CONVERT(1, 'System.Boolean') IN ('True')", vec![1]),
            ("CONVERT(1, 'System.Boolean') IN (true, 1)", vec![1]),
        ] {
            assert_eq!(
                table.select_ids(Some(filter), None).unwrap(),
                expected,
                "{filter}"
            );
        }
        for filter in [
            "CONVERT(0, 'System.Boolean') < true",
            "CONVERT(0, 'System.Boolean') >= 'False'",
            "CONVERT(1, 'System.Boolean') IN (1)",
            "CONVERT(1, 'System.Boolean') IN (false, 1)",
            "id > 0 AND flag = 'bad'",
            "id < 0 OR flag = 'bad'",
            "n > 0 OR flag = 'bad'",
            "1 = 1 OR CONVERT('bad', 'System.Int64') = 0",
            "id > 0 OR CONVERT('bad', 'System.Int64') = 0",
            "1 IN (1, CONVERT('bad', 'System.Int32'))",
            "s IN ('1', CONVERT('bad', 'System.Int32'))",
            "IIF(1 = 1 OR CONVERT('bad', 'System.Int32') = 1, 1, 2) = 1",
        ] {
            assert!(table.select_ids(Some(filter), None).is_err(), "{filter}");
        }
        let left_error = table
            .select_ids(Some("CONVERT('bad', 'System.Int32') IN (1 % 0)"), None)
            .unwrap_err();
        assert!(
            matches!(left_error, DataTableQueryError::Filter(message) if message.contains("CONVERT"))
        );
        let left_error = table
            .select_ids(Some("(1 % 0) IN (CONVERT('bad', 'System.Int32'))"), None)
            .unwrap_err();
        assert!(
            matches!(left_error, DataTableQueryError::Filter(message) if message.contains("remainder by zero"))
        );
    }

    #[test]
    fn filters_and_sorts_rows() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.add_column("age".into(), DataKind::Int16, true);
        for (name, age) in [("Name1", 11), ("Name2", 21), ("Name3", 18), ("Name5", 18)] {
            table
                .add_row(&[
                    ("name".into(), DataValue::String(name.into())),
                    ("age".into(), DataValue::Int(age)),
                ])
                .unwrap();
        }
        assert_eq!(
            table
                .select_ids(Some("age >= 18"), Some("age ASC, name DESC"))
                .unwrap(),
            vec![4, 3, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("name LIKE 'Name*' AND age <> 11"), None)
                .unwrap(),
            vec![2, 3, 4]
        );
    }

    #[test]
    fn explicit_sort_uses_selected_index_for_ties() {
        fn make_table() -> DataTable {
            let mut table = DataTable::new();
            table.add_column("x".into(), DataKind::Int64, true);
            table.add_column("y".into(), DataKind::Int64, true);
            for (id, x, y) in [
                (4, 2, 2),
                (1, 3, 1),
                (3, 1, 2),
                (2, 2, 1),
                (5, 1, 1),
                (6, 2, 3),
            ] {
                table
                    .add_row_nullable_at(
                        id,
                        &[
                            ("x".into(), Some(DataValue::Int(x))),
                            ("y".into(), Some(DataValue::Int(y))),
                        ],
                    )
                    .unwrap();
            }
            table
        }

        let mut table = make_table();
        assert_eq!(
            table.select_ids(None, Some("x ASC, id DESC")).unwrap(),
            vec![5, 3, 6, 4, 2, 1]
        );
        for filter in [None, Some("x > 0"), Some("y > 0")] {
            assert_eq!(
                table.select_ids(filter, Some("x ASC")).unwrap(),
                vec![5, 3, 6, 4, 2, 1]
            );
        }
        assert_eq!(
            table.select_ids(Some("x = 2"), Some("x ASC")).unwrap(),
            vec![6, 4, 2]
        );
        assert_eq!(
            table.select_ids(Some("x > 0"), Some("x DESC")).unwrap(),
            vec![1, 4, 2, 6, 3, 5]
        );
        let restored: DataTable =
            serde_json::from_slice(&serde_json::to_vec(&table).unwrap()).unwrap();
        assert_eq!(
            restored.select_ids(None, Some("x ASC")).unwrap(),
            vec![5, 3, 6, 4, 2, 1]
        );
        table
            .set_cell(4, "x", Some(&DataValue::Int(2)), true)
            .unwrap();
        assert_eq!(
            table.select_ids(None, Some("x ASC")).unwrap(),
            vec![3, 5, 4, 2, 6, 1]
        );

        let table = make_table();
        assert_eq!(
            table.select_ids(Some("y > 0"), Some("x ASC")).unwrap(),
            vec![5, 3, 2, 4, 6, 1]
        );
    }

    #[test]
    fn unsorted_select_uses_datatable_index_order() {
        use crate::data_table::UniqueConstraint;

        let mut table = DataTable::new();
        table.add_column("x".into(), DataKind::Int64, true);
        table.add_column("y".into(), DataKind::Int64, true);
        table.add_column("name".into(), DataKind::String, true);
        for (id, x, y, name) in [
            (4, Some(20), Some(2), Some("B")),
            (1, Some(30), Some(1), Some("A")),
            (3, Some(10), Some(2), Some("B")),
            (2, Some(20), Some(1), Some("A")),
            (5, None, Some(3), None),
            (6, Some(10), None, Some("A")),
        ] {
            table
                .add_row_nullable_at(
                    id,
                    &[
                        ("x".into(), x.map(DataValue::Int)),
                        ("y".into(), y.map(DataValue::Int)),
                        (
                            "name".into(),
                            name.map(|value| DataValue::String(value.into())),
                        ),
                    ],
                )
                .unwrap();
        }

        for (filter, expected) in [
            (None, vec![1, 2, 3, 4, 5, 6]),
            (Some("x > 0"), vec![3, 6, 4, 2, 1]),
            (Some("x = 20"), vec![4, 2]),
            (Some("x <> 10"), vec![1, 2, 4]),
            (Some("x IN (10, 20, 30)"), vec![1, 2, 3, 4, 6]),
            (Some("x IS NOT NULL"), vec![1, 2, 3, 4, 6]),
            (Some("x > 0 AND y > 0"), vec![3, 2, 4, 1]),
            (Some("y > 0 AND x > 0"), vec![3, 2, 4, 1]),
            (Some("x > 0 OR y > 0"), vec![1, 2, 3, 4, 5, 6]),
            (Some("id > 0 AND x > 0"), vec![1, 2, 3, 4, 6]),
            (Some("x + 1 > 0"), vec![1, 2, 3, 4, 6]),
            (Some("x > 0 AND name LIKE 'A%'"), vec![6, 2, 1]),
        ] {
            assert_eq!(
                table.select_ids(filter, None).unwrap(),
                expected,
                "{filter:?}"
            );
            table.clear_select_indexes();
        }
        assert_eq!(
            table.select_ids(Some("x > 0"), Some("x DESC")).unwrap(),
            vec![1, 4, 2, 3, 6]
        );

        let mut unique = DataTable::new();
        unique.add_column("x".into(), DataKind::Int64, true);
        unique.add_column("y".into(), DataKind::Int64, true);
        unique.constraints.push(UniqueConstraint {
            columns: vec![2],
            primary_key: false,
        });
        for (id, x, y) in [(4, 20, 4), (1, 30, 1), (3, 10, 3), (2, 20, 2)] {
            unique
                .add_row_nullable_at(
                    id,
                    &[
                        ("x".into(), Some(DataValue::Int(x))),
                        ("y".into(), Some(DataValue::Int(y))),
                    ],
                )
                .unwrap();
        }
        assert_eq!(
            unique.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
            vec![1, 2, 3, 4]
        );

        let before = table.allocation_bytes().unwrap();
        let plan = table.compile_query(Some("x = 20"), None).unwrap();
        assert!(table.select_ids_with_plan_and_limit(&plan, before).is_err());
        assert_eq!(table.select_index_count(), 0);
        assert_eq!(table.select_ids(Some("x = 20"), None).unwrap(), vec![4, 2]);
        assert_eq!(table.select_index_count(), 1);
        assert_eq!(
            table.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
            vec![3, 4, 2, 1]
        );
        let restored: DataTable =
            serde_json::from_slice(&serde_json::to_vec(&table).unwrap()).unwrap();
        assert!(restored.validate_snapshot().is_ok());
        assert_eq!(
            restored.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
            vec![3, 4, 2, 1]
        );
        let (schema, data) = crate::data_table_xml::to_xml("db", &table).unwrap();
        let imported = crate::data_table_xml::from_xml("db", &schema, &data).unwrap();
        assert_eq!(imported.select_index_count(), 0);
        assert_eq!(
            imported.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
            vec![3, 2, 4, 1]
        );
        let mut malformed = serde_json::to_value(&table).unwrap();
        malformed["selectIndexes"] = serde_json::json!([[[100_000, false]]]);
        let malformed: DataTable = serde_json::from_value(malformed).unwrap();
        assert!(malformed.validate_snapshot().is_err());
        assert!(
            table
                .set_cell(4, "missing", Some(&DataValue::Int(0)), true)
                .is_err()
        );
        assert_eq!(table.select_index_count(), 1);
        table
            .set_cell(4, "x", Some(&DataValue::Int(20)), true)
            .unwrap();
        assert_eq!(table.select_index_count(), 0);
        assert_eq!(
            table.select_ids(Some("x > 0 AND y > 0"), None).unwrap(),
            vec![3, 2, 4, 1]
        );
        table.select_ids(None, Some("x DESC")).unwrap();
        assert_eq!(
            table.select_ids(Some("x > 0"), None).unwrap(),
            vec![1, 4, 2, 3, 6]
        );
    }

    #[test]
    fn matches_datatable_bracket_identifier_rules() {
        let mut table = DataTable::new();
        table.add_column("a]b".into(), DataKind::String, false);
        table
            .add_row(&[("a]b".into(), DataValue::String("b".into()))])
            .unwrap();
        table
            .add_row(&[("a]b".into(), DataValue::String("a".into()))])
            .unwrap();
        assert_eq!(
            table.select_ids(Some("[a\\]b] = 'a'"), None).unwrap(),
            vec![2]
        );
        assert_eq!(
            table.select_ids(None, Some("[a]b] ASC")).unwrap(),
            vec![2, 1]
        );
        assert!(table.select_ids(Some("[a\\]"), None).is_err());
        assert!(table.select_ids(None, Some("[a]]b] ASC")).is_err());
        assert!(table.select_ids(None, Some("[a\\]b] ASC")).is_err());
        assert!(table.select_ids(None, Some("[a]b ASC")).is_err());

        let mut escaped = DataTable::new();
        escaped.add_column("a\\b".into(), DataKind::String, false);
        escaped.add_column("a`b".into(), DataKind::String, false);
        escaped.add_column("a\\".into(), DataKind::String, false);
        escaped
            .add_row(&[
                ("a\\b".into(), DataValue::String("slash".into())),
                ("a`b".into(), DataValue::String("tick".into())),
                ("a\\".into(), DataValue::String("trailing".into())),
            ])
            .unwrap();
        assert_eq!(
            escaped
                .select_ids(
                    Some("[a\\b] = 'slash' AND [a`b] = 'tick' AND [a\\\\] = 'trailing'"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
    }

    #[test]
    fn bracketed_boolean_keywords_are_column_names() {
        let mut table = DataTable::new();
        table.add_column("True".into(), DataKind::Boolean, false);
        table.add_column("False".into(), DataKind::Boolean, false);
        for value in [false, true] {
            table
                .add_row(&[
                    ("True".into(), DataValue::Boolean(value)),
                    ("False".into(), DataValue::Boolean(value)),
                ])
                .unwrap();
        }
        assert_eq!(
            table.select_ids(Some("[True] = TRUE"), None).unwrap(),
            vec![2]
        );
        assert_eq!(
            table.select_ids(Some("[False] = FALSE"), None).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn complex_like_patterns_preserve_linguistic_matches() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, false);
        table
            .add_row(&[("Name".into(), DataValue::String("👨👩👧👦".into()))])
            .unwrap();
        for pattern in ["👨‍👩‍👧‍👦", "👨‍👩‍👧‍👦%", "%👨‍👩‍👧‍👦", "%👨‍👩‍👧‍👦%"]
        {
            assert_eq!(
                table
                    .select_ids(Some(&format!("Name LIKE '{pattern}'")), None)
                    .unwrap(),
                vec![1]
            );
        }
    }

    #[test]
    fn decimal_comparison_rejects_thousands_separators() {
        let mut table = DataTable::new();
        table.add_column("Price".into(), DataKind::Decimal, false);
        table
            .add_row(&[(
                "Price".into(),
                DataValue::Decimal(DecimalValue::parse("1250").unwrap()),
            )])
            .unwrap();
        for value in ["12,50", "1,250", ",1250"] {
            assert!(
                table
                    .select_ids(Some(&format!("Price = '{value}'")), None)
                    .is_err()
            );
        }
        assert_eq!(
            table.select_ids(Some("Price = '1250'"), None).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn converts_datetime_to_the_fixed_datatable_string() {
        let mut table = DataTable::new();
        table.add_column("when".into(), DataKind::DateTime, true);
        table
            .add_row(&[(
                "when".into(),
                DataValue::DateTime(DateTimeValue::parse("2024-03-01 13:02:03").unwrap()),
            )])
            .unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT(when, 'System.String') = '03/01/2024 13:02:03'"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("when = '03/01/2024 13:02:03'"), None)
                .unwrap(),
            vec![1]
        );
    }

    #[test]
    fn point_cache_preserves_string_collation_and_invalid_utf16_errors() {
        use crate::data_table::DataTableIndexCache;
        use brera_core::EraString;

        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.add_column("sort".into(), DataKind::Int64, true);
        for (name, sort) in [("A ", 2), ("a", 1), ("b", 3)] {
            table
                .add_row(&[
                    ("name".into(), DataValue::String(name.into())),
                    ("sort".into(), DataValue::Int(sort)),
                ])
                .unwrap();
        }
        for case_sensitive in [true, false] {
            table.set_case_sensitive(case_sensitive);
            let plan = table
                .compile_query(Some("name = 'a'"), Some("sort ASC"))
                .unwrap();
            let (column, value) = plan.point_key().unwrap();
            let mut cache = DataTableIndexCache::default();
            let candidate = cache.point_rows(&table, column, &value).unwrap();
            assert_eq!(
                table
                    .select_ids_with_plan_and_candidate(
                        &plan,
                        crate::data_table::MAX_DATA_TABLE_BYTES,
                        Some(&candidate)
                    )
                    .unwrap(),
                table.select_ids_with_plan(&plan).unwrap()
            );
        }
        table
            .add_row(&[(
                "name".into(),
                DataValue::String(EraString::from_utf16([0xd800])),
            )])
            .unwrap();
        let plan = table.compile_query(Some("name = 'a'"), None).unwrap();
        let (column, value) = plan.point_key().unwrap();
        let mut cache = DataTableIndexCache::default();
        assert!(cache.point_rows(&table, column, &value).is_none());
        assert!(table.select_ids_with_plan(&plan).is_err());
    }

    #[test]
    fn compares_datetime_columns_with_string_literals() {
        let mut table = DataTable::new();
        table.add_column("when".into(), DataKind::DateTime, false);
        table
            .add_row(&[(
                "when".into(),
                DataValue::DateTime(DateTimeValue::parse("2024-03-01 12:00:00").unwrap()),
            )])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("when = '2024-03-01T12:00:00'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("when >= '2024-03-01T12:00:00'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("when IN ('2024-03-01T12:00:00')"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("'2024-03-01T12:00:00' = when"), None,)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("'2024-03-01T12:00:00' IN (when)"), None)
                .unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("'not-a-date' IN (when)"), None)
                .is_err()
        );
        assert!(table.select_ids(Some("when = 'not-a-date'"), None).is_err());
    }

    #[test]
    fn honors_case_and_null_semantics() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        table.add_row(&[]).unwrap();
        table
            .add_row(&[("Name".into(), DataValue::String("Value".into()))])
            .unwrap();
        assert_eq!(
            table.select_ids(Some("Name IS NULL"), None).unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("Name = 'value'"), None)
                .unwrap()
                .is_empty()
        );
        table.case_sensitive = false;
        assert_eq!(
            table.select_ids(Some("name = 'value'"), None).unwrap(),
            vec![2]
        );
    }

    #[test]
    fn matches_datatable_null_logical_composition() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Int64, true);
        table
            .add_row(&[("value".into(), DataValue::Int(0))])
            .unwrap();
        table
            .add_row(&[("value".into(), DataValue::Int(1))])
            .unwrap();
        table.add_row(&[]).unwrap();

        for (filter, expected) in [
            ("value = NULL OR value = 1", vec![2]),
            ("value = 1 OR value = NULL", vec![2]),
            ("NOT (value = NULL OR value = 1)", vec![1]),
            ("NOT (value = NULL AND value = 1)", vec![]),
            ("NOT (value = 1 AND value = NULL)", vec![1]),
            ("NOT (value = 0 AND value = NULL)", vec![2]),
            ("NOT (value = NULL)", vec![]),
        ] {
            assert_eq!(
                table.select_ids(Some(filter), None).unwrap(),
                expected,
                "{filter}"
            );
        }
    }

    #[test]
    fn evaluates_computed_substrings_and_mixed_values() {
        let mut table = DataTable::new();
        table.add_column("v".into(), DataKind::Int64, true);
        table.add_column("s".into(), DataKind::String, true);
        table
            .add_row(&[
                ("v".into(), DataValue::Int(0)),
                ("s".into(), DataValue::String("abc".into())),
            ])
            .unwrap();
        table
            .add_row(&[
                ("v".into(), DataValue::Int(1)),
                ("s".into(), DataValue::String("bcd".into())),
            ])
            .unwrap();
        table.add_row(&[]).unwrap();
        for (filter, expected) in [
            (
                "SUBSTRING(s, CONVERT(CONVERT('1', 'System.Int32'), 'System.Int32') + v, 1 + 1) = 'ab'",
                vec![1],
            ),
            ("SUBSTRING(s, 1, v + 1) = 'a'", vec![1]),
            ("'v=' + v = 'v=0'", vec![1]),
            ("v + s = '0abc'", vec![1]),
            ("s + TRUE = 'abcTrue'", vec![1]),
            ("TRUE + s = 'Trueabc'", vec![1]),
            ("s + 1.50 = 'abc1.50'", vec![1]),
            ("1.50 + s = '1.50abc'", vec![1]),
            ("ISNULL(s, 1) IS NOT NULL", vec![1, 2, 3]),
            ("IIF(v = 1, s, 1) IS NOT NULL", vec![1, 2, 3]),
        ] {
            for _ in 0..2 {
                assert_eq!(
                    table.select_ids(Some(filter), None).unwrap(),
                    expected,
                    "{filter}"
                );
            }
        }
        assert!(
            table
                .select_ids(Some("IIF(v = 1, 'yes', 2) = 'yes'"), None)
                .is_err()
        );
        assert!(
            table
                .select_ids(Some("SUBSTRING(s, v, 1) = 'a'"), None)
                .is_err()
        );
    }

    #[test]
    fn preserves_integer_width_in_query_arithmetic() {
        let mut table = DataTable::new();
        for (name, kind) in [
            ("i16max", DataKind::Int16),
            ("i16min", DataKind::Int16),
            ("i32max", DataKind::Int32),
            ("i32min", DataKind::Int32),
            ("i64min", DataKind::Int64),
        ] {
            table.add_column(name.into(), kind, false);
        }
        table
            .add_row(&[
                ("i16max".into(), DataValue::Int(i16::MAX.into())),
                ("i16min".into(), DataValue::Int(i16::MIN.into())),
                ("i32max".into(), DataValue::Int(i32::MAX.into())),
                ("i32min".into(), DataValue::Int(i32::MIN.into())),
                ("i64min".into(), DataValue::Int(i64::MIN)),
            ])
            .unwrap();
        for filter in [
            "i32max + 1 = 2147483648",
            "i32max * 2 = 4294967294",
            "i16max + CONVERT(1, 'System.Int16') = 32768",
            "CONVERT(127, 'System.SByte') + CONVERT(1, 'System.SByte') = 128",
            "CONVERT(255, 'System.Byte') + CONVERT(1, 'System.Byte') = 256",
            "LEN('abc') + 2147483647 = 2147483650",
        ] {
            assert!(table.select_ids(Some(filter), None).is_err(), "{filter}");
        }
        for filter in [
            "i16max + 1 = 32768",
            "i32max + CONVERT(1, 'System.Int64') = 2147483648",
            "CONVERT(127, 'System.SByte') + CONVERT(1, 'System.Byte') = 128",
            "-i16min = 32768",
            "-i32min = -2147483648",
            "-i64min = i64min",
            "-CONVERT('-9223372036854775808', 'System.Int64') = CONVERT('-9223372036854775808', 'System.Int64')",
            "i32min % -1 = 0",
            "SUM(i32max) + 1 = 2147483648",
            "-2147483648 + -1 = -2147483649",
            "-9223372036854775808 + -1 = -9223372036854775809",
            "-0009223372036854775808 + -1 = -9223372036854775809",
        ] {
            assert_eq!(
                table.select_ids(Some(filter), None).unwrap(),
                vec![1],
                "{filter}"
            );
        }
    }

    #[test]
    fn validates_substring_ranges_and_mixed_scalar_branches() {
        let mut table = DataTable::new();
        table.add_column("v".into(), DataKind::Int64, false);
        table.add_column("empty".into(), DataKind::String, true);
        table.add_row(&[("v".into(), DataValue::Int(1))]).unwrap();
        for filter in [
            "SUBSTRING('abc', v + 4, v - 1) = ''",
            "SUBSTRING('abc', v + 4, 1) IS NULL",
            "SUBSTRING('abc', -2147483648, 0) = ''",
            "SUBSTRING(empty, v + 2147483647, v) IS NULL",
            "SUBSTRING('abc', NULL, v % 0) IS NULL",
            "SUBSTRING(NULL, 1.0, 1) IS NULL",
            "SUBSTRING(NULL, TRUE, 1) IS NULL",
            "SUBSTRING('abc', NULL, 1.0) IS NULL",
            "SUBSTRING('abc', IIF(v = 1, '1', 1), NULL) IS NULL",
            "LEN(IIF(v = 1, 'abc', 2)) = 3",
            "TRIM(IIF(v = 1, ' abc ', 2)) = 'abc'",
            "SUBSTRING(IIF(v = 1, 'abc', 2), 1, 1) = 'a'",
            "SUBSTRING('abc', IIF(v = 1, 1, 1.0), 1) = 'a'",
            "LEN(ISNULL('abc', 2)) = 3",
            "-IIF(v = 1, 2, 'x') = -2",
            "+IIF(v = 1, 2, 'x') = 2",
            "IIF(v = 1, 3, 'x') % 2 = 1",
            "IIF(v = 1, NULL, 'x') % 2 IS NULL",
            "IIF(v = 1, NULL, 1) % 'a' IS NULL",
            "IIF(v = 1, NULL, 'x') % 1.0 IS NULL",
            "LEN(IIF(v = 1, NULL, 2)) IS NULL",
            "SUBSTRING('abc', IIF(v = 1, NULL, 1.0), 1) IS NULL",
        ] {
            assert_eq!(
                table.select_ids(Some(filter), None).unwrap(),
                vec![1],
                "{filter}"
            );
        }
        for filter in [
            "SUBSTRING('abc', 1, 2147483648) = 'abc'",
            "SUBSTRING('abc', 3, 2147483647) = 'c'",
            "SUBSTRING('abc', 2147483648, NULL) IS NULL",
            "SUBSTRING('abc', NULL, 1 % 0) IS NULL",
            "SUBSTRING(empty, 1 % 0, 1) IS NULL",
            "SUBSTRING('abc', IIF(v = 1, 1.0, 1), NULL) IS NULL",
            "SUBSTRING('abc', IIF(v = 1, 1.0, 1), 1) = 'a'",
            "SUBSTRING('abc', 1.0, 1) IS NULL",
            "LEN(IIF(v = 1, 2, 'abc')) = 3",
            "TRIM(IIF(v = 1, 2, 'abc')) = 'abc'",
            "SUBSTRING(IIF(v = 1, 2, 'abc'), 1, 1) = 'a'",
            "-IIF(v = 1, 'x', 2) = -2",
            "+IIF(v = 1, 'x', 2) = 2",
            "IIF(v = 1, 'x', 2) % 2 = 0",
            "IIF(v = 1, 1, NULL) % 'a' IS NULL",
        ] {
            assert!(table.select_ids(Some(filter), None).is_err(), "{filter}");
        }
    }

    #[test]
    fn evaluates_string_and_null_functions() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table.add_column("alias".into(), DataKind::String, true);
        table
            .add_row(&[("name".into(), DataValue::String("  Alpha  ".into()))])
            .unwrap();
        table
            .add_row(&[
                ("name".into(), DataValue::String("Beta".into())),
                ("alias".into(), DataValue::String("B".into())),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("LEN(TRIM(name)) >= 4"), None)
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("ISNULL(alias, 'missing') = 'missing'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("SUBSTRING(TRIM(name), 2, 3) = 'lph'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("id IN (1, 3) OR name NOT IN ('Beta')"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT(id, 'System.String') = '1' AND CONVERT('1', 'System.Int16') = 1"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("CONVERT('40000', 'System.Int16') = 1"), None)
                .is_err()
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT(id, 'System.Boolean') = TRUE AND id = 2"),
                    None,
                )
                .unwrap(),
            vec![2]
        );
        assert_eq!(
            table
                .select_ids(Some("CONVERT('0', 'System.Boolean') = FALSE"), None)
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT(CONVERT('0.00', 'System.Decimal'), 'System.Boolean') = FALSE"),
                    None,
                )
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT('1.50', 'System.Decimal') + CONVERT('2.25', 'System.Decimal') = CONVERT('3.75', 'System.Decimal')"),
                    None,
                )
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT('7.5', 'System.Decimal') / CONVERT('2.5', 'System.Decimal') = CONVERT(3, 'System.Decimal')"),
                    None,
                )
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT('2024-02-29', 'System.DateTime') < CONVERT('2024-03-01 00:00:00', 'System.DateTime')"),
                    None,
                )
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("id + 2 * 3 = 7 OR (-id) = -2"), None)
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("id-1 = 0 AND id > -9223372036854775808"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("name + alias = 'BetaB'"), None)
                .unwrap(),
            vec![2]
        );
        assert_eq!(
            table
                .select_ids(Some("IIF(alias IS NULL, name, alias) = '  Alpha  '"), None)
                .unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("IIF(TRUE, 1, 1 % 0) = 1"), None)
                .is_err()
        );
        assert!(table.select_ids(Some("id > 0 OR 1 % 0 = 0"), None).is_err());
        assert!(
            table
                .select_ids(Some("ISNULL(1, 1 % 0) = 1"), None)
                .is_err()
        );
        assert_eq!(
            table
                .select_ids(
                    Some(
                        "COUNT(alias) = 1 AND SUM(id) = 3 AND AVG(id) = 1 AND MIN(name) = '  Alpha  ' AND MAX(name) = 'Beta'",
                    ),
                    None,
                )
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("id / 0 > 0"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("id / 0 = 1"), None).unwrap(),
            Vec::<i64>::new()
        );
        assert_eq!(
            table.select_ids(Some("0 / 0 < 0"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("0 / 0 = 0 / 0"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("-id / 0 < 0"), None).unwrap(),
            vec![1, 2]
        );
        assert!(table.select_ids(Some("SUM(name) = 1"), None).is_err());
    }

    #[test]
    fn averages_integer_values_without_i64_sum_overflow() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Int64, false);
        table
            .add_row(&[("value".into(), DataValue::Int(i64::MAX))])
            .unwrap();
        table
            .add_row(&[("value".into(), DataValue::Int(i64::MAX))])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("AVG(value) = 9223372036854775807"), None)
                .unwrap(),
            vec![1, 2]
        );
        assert!(table.select_ids(Some("SUM(value) = 1"), None).is_err());

        let mut negative = DataTable::new();
        negative.add_column("value".into(), DataKind::Int64, false);
        negative
            .add_row(&[("value".into(), DataValue::Int(i64::MIN))])
            .unwrap();
        negative
            .add_row(&[("value".into(), DataValue::Int(i64::MIN))])
            .unwrap();
        assert_eq!(
            negative
                .select_ids(Some("AVG(value) = -9223372036854775808"), None)
                .unwrap(),
            vec![1, 2]
        );

        let mut intermediate = DataTable::new();
        intermediate.add_column("value".into(), DataKind::Int64, false);
        for value in [i64::MAX, i64::MAX, -i64::MAX] {
            intermediate
                .add_row(&[("value".into(), DataValue::Int(value))])
                .unwrap();
        }
        assert!(
            intermediate
                .select_ids(Some("SUM(value) = 0"), None)
                .is_err()
        );
        assert_eq!(
            intermediate
                .select_ids(Some("AVG(value) = 3074457345618258602"), None)
                .unwrap(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn evaluates_inferred_numeric_literals_and_rejects_non_integer_modulo() {
        let mut table = DataTable::new();
        table.add_column("decimal".into(), DataKind::Decimal, true);
        table.add_column("single".into(), DataKind::Single, true);
        table.add_column("double".into(), DataKind::Double, true);
        table
            .add_row(&[
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("1.5").unwrap()),
                ),
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(1.2)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(1.5)),
                ),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some("decimal = 1.5 AND double = 1.5e0 AND 1.2 + 1 = 2.2"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table.select_ids(Some("single = 1.2"), None).unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("single = 1.2e0"), None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            table
                .select_ids(Some("single + 0 = 1.2 AND single + 1.5 = 2.7"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("9223372036854775808 = 9223372036854775808"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table.select_ids(
                Some(
                    "+1.5 = 1.5 AND +1e2 = 100 AND IIF(id = 1, 1, 1.5) = 1.0 AND ISNULL(1, 1.5) = 1",
                ),
                None,
            )
            .unwrap(),
            vec![1]
        );
        assert!(table.select_ids(Some("decimal % 1 = 0"), None).is_err());
        assert!(table.select_ids(Some("double % 1e0 = 0"), None).is_err());
        assert!(table.select_ids(Some("1e = 1"), None).is_err());
        assert!(table.select_ids(Some("1e+ = 1"), None).is_err());

        let mut dotted = DataTable::new();
        dotted.add_column("a.5".into(), DataKind::Decimal, false);
        dotted
            .add_row(&[(
                "a.5".into(),
                DataValue::Decimal(DecimalValue::parse("0.5").unwrap()),
            )])
            .unwrap();
        assert_eq!(
            dotted.select_ids(Some("[a.5] = .5"), None).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn converts_single_and_double_values() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Double, false);
        table
            .add_row(&[(
                "value".into(),
                DataValue::Double(super::Float64Value::new(1.5)),
            )])
            .unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some(
                        "CONVERT('1.5', 'System.Double') = 1.5 AND CONVERT('1.5', 'System.Single') = 1.5 AND CONVERT(1.5, 'System.Double') = 1.5 AND CONVERT(1.5, 'System.Single') = 1.5",
                    ),
                    None,
                )
                .unwrap(),
            vec![1]
        );
    }

    #[test]
    fn aggregates_decimal_and_float_columns_with_nulls() {
        let mut table = DataTable::new();
        table.add_column("decimal".into(), DataKind::Decimal, true);
        table.add_column("single".into(), DataKind::Single, true);
        table.add_column("double".into(), DataKind::Double, true);
        table
            .add_row(&[
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("1.5").unwrap()),
                ),
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(1.5)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(1.5)),
                ),
            ])
            .unwrap();
        table
            .add_row(&[
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("2.5").unwrap()),
                ),
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(2.5)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(2.5)),
                ),
            ])
            .unwrap();
        table.add_row(&[]).unwrap();
        assert_eq!(
            table.select_ids(
                Some("SUM(decimal) = 4.0 AND AVG(decimal) = 2.0 AND SUM(single) = 4.0 AND AVG(single) = 2.0 AND SUM(double) = 4.0 AND AVG(double) = 2.0"),
                None,
            )
            .unwrap(),
            vec![1, 2, 3]
        );

        let mut overflow = DataTable::new();
        overflow.add_column("decimal".into(), DataKind::Decimal, true);
        let max = DecimalValue::parse("79228162514264337593543950335").unwrap();
        overflow
            .add_row(&[("decimal".into(), DataValue::Decimal(max))])
            .unwrap();
        overflow
            .add_row(&[("decimal".into(), DataValue::Decimal(max))])
            .unwrap();
        assert!(overflow.select_ids(Some("SUM(decimal) = 0"), None).is_err());
        assert!(overflow.select_ids(Some("AVG(decimal) = 0"), None).is_err());
    }

    #[test]
    fn max_propagates_nan_for_float_columns() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Double, true);
        table
            .add_row(&[(
                "value".into(),
                DataValue::Double(super::Float64Value::new(2.5)),
            )])
            .unwrap();
        table
            .add_row(&[(
                "value".into(),
                DataValue::Double(super::Float64Value::new(-1.5)),
            )])
            .unwrap();
        table.add_row(&[]).unwrap();
        table
            .add_row(&[(
                "value".into(),
                DataValue::Double(super::Float64Value::new(f64::NAN)),
            )])
            .unwrap();
        assert!(
            table
                .select_ids(Some("MAX(value) > 0"), None)
                .unwrap()
                .is_empty()
        );
        assert!(
            table
                .select_ids(Some("MAX(value) = 2.5"), None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            table.select_ids(Some("MAX(value) < 3"), None).unwrap(),
            vec![1, 2, 3, 4]
        );
    }

    #[test]
    fn coerces_single_float_and_boolean_comparisons_like_datatable() {
        let mut table = DataTable::new();
        table.add_column("single".into(), DataKind::Single, false);
        table.add_column("double".into(), DataKind::Double, false);
        table.add_column("decimal".into(), DataKind::Decimal, false);
        table.add_column("flag".into(), DataKind::Boolean, false);
        table
            .add_row(&[
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(1.5)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(1.5)),
                ),
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("1.5").unwrap()),
                ),
                ("flag".into(), DataValue::Boolean(true)),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some(
                        "single = '1.5' AND double = '1.5' AND decimal = '1.5' AND flag = 1 AND flag = 1.0",
                    ),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        table
            .add_row(&[
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(1.0)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(1.0)),
                ),
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("1").unwrap()),
                ),
                ("flag".into(), DataValue::Boolean(true)),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("single = TRUE AND decimal = TRUE"), None)
                .unwrap(),
            vec![2]
        );
        assert_eq!(table.select_ids(Some("single = 1"), None).unwrap(), vec![2]);
        assert!(
            table
                .select_ids(Some("single = 'not-a-number'"), None)
                .is_err()
        );
        assert!(table.select_ids(Some("single = ',1.0'"), None).is_err());
        assert_eq!(
            super::normalize_comparison_float("+Infinity").as_deref(),
            Some("inf")
        );
        assert_eq!(
            super::normalize_comparison_float("-NaN").as_deref(),
            Some("NaN")
        );
        assert_eq!(super::normalize_comparison_float("inf"), None);

        table
            .add_row(&[
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(1234.0)),
                ),
                (
                    "double".into(),
                    DataValue::Double(super::Float64Value::new(1234.0)),
                ),
                (
                    "decimal".into(),
                    DataValue::Decimal(DecimalValue::parse("1234").unwrap()),
                ),
                ("flag".into(), DataValue::Boolean(true)),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("single = '1,234' AND double = '1,234'"), None)
                .unwrap(),
            vec![3]
        );

        let mut boundary = DataTable::new();
        boundary.add_column("single".into(), DataKind::Single, false);
        boundary.add_column("integer".into(), DataKind::Int64, false);
        boundary
            .add_row(&[
                (
                    "single".into(),
                    DataValue::Single(super::Float32Value::new(16_777_216.0)),
                ),
                ("integer".into(), DataValue::Int(16_777_217)),
            ])
            .unwrap();
        assert_eq!(
            boundary.select_ids(Some("single = integer"), None).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn averages_single_values_with_double_precision_accumulation() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Single, false);
        for value in [16_777_216.0, 1.0, 1.0] {
            table
                .add_row(&[(
                    "value".into(),
                    DataValue::Single(super::Float32Value::new(value)),
                )])
                .unwrap();
        }
        assert_eq!(
            table
                .select_ids(Some("AVG(value) = 5592406"), None)
                .unwrap(),
            vec![1, 2, 3]
        );
        assert_eq!(
            table
                .select_ids(Some("SUM(value) = 16777216"), None)
                .unwrap(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn follows_datatable_like_and_null_rules() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        table.add_row(&[]).unwrap();
        table
            .add_row(&[("Name".into(), DataValue::String("value".into()))])
            .unwrap();
        table
            .add_row(&[("Name".into(), DataValue::String("*".into()))])
            .unwrap();
        assert!(
            table
                .select_ids(Some("Name LIKE 'valu_'"), None)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'value%'"), None).unwrap(),
            vec![2]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '[*]'"), None).unwrap(),
            vec![3]
        );
        assert!(table.select_ids(Some("Name LIKE 'v%ue'"), None).is_err());
        assert_eq!(
            table.select_ids(Some("Name NOT LIKE 'v%'"), None).unwrap(),
            vec![3]
        );
        assert_eq!(
            table
                .select_ids(Some("NOT (Name LIKE 'v%')"), None)
                .unwrap(),
            vec![3]
        );
    }

    #[test]
    fn follows_datatable_linguistic_like_rules() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        for value in ["é", "e\u{301}", "a\u{ad}b", "ab", "a\u{200b}b", "e"] {
            table
                .add_row(&[("Name".into(), DataValue::String(value.into()))])
                .unwrap();
        }
        assert_eq!(
            table.select_ids(Some("Name LIKE 'é'"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("Name LIKE 'e\u{301}'"), None)
                .unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'ab'"), None).unwrap(),
            vec![3, 4, 5]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'a%'"), None).unwrap(),
            vec![3, 4, 5]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%b'"), None).unwrap(),
            vec![3, 4, 5]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%a%'"), None).unwrap(),
            vec![3, 4, 5]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'e%'"), None).unwrap(),
            vec![6]
        );
        table.case_sensitive = false;
        assert_eq!(
            table.select_ids(Some("Name LIKE 'É'"), None).unwrap(),
            vec![1, 2]
        );
    }

    #[test]
    fn hangul_contains_fast_path_agrees_with_linguistic_search() {
        fn linguistic_contains(value: &str, literal: &str, case_sensitive: bool) -> bool {
            if super::compare_text("", literal, case_sensitive) == std::cmp::Ordering::Equal {
                return true;
            }
            let nonignorable = super::like_literal_nonignorable_count(literal, case_sensitive);
            let clusters = super::like_clusters(value, case_sensitive);
            for start in 0..clusters.len() {
                let mut seen = 0;
                for end in start..clusters.len() {
                    if !clusters[end].2 {
                        seen += 1;
                    }
                    if super::compare_text(
                        &value[clusters[start].0..clusters[end].1],
                        literal,
                        case_sensitive,
                    ) == std::cmp::Ordering::Equal
                    {
                        return true;
                    }
                    if seen > nonignorable {
                        break;
                    }
                }
            }
            false
        }

        let alphabet = ['가', '각', '나', '힣', 'A', 'a', '1', '-', ' '];
        let mut state = 0x9e37_79b9_u32;
        for _ in 0..1000 {
            let mut next = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                alphabet[(state as usize) % alphabet.len()]
            };
            let value: String = (0..12).map(|_| next()).collect();
            let literal: String = (0..3).map(|_| next()).collect();
            for case_sensitive in [true, false] {
                assert_eq!(
                    super::like_contains(&value, &literal, case_sensitive),
                    linguistic_contains(&value, &literal, case_sensitive),
                    "{value:?} {literal:?} {case_sensitive}"
                );
            }
        }
        assert!(super::like_contains("ABC가나다", "c가나", false));
        assert!(super::like_contains(
            "한글 문장과 영어 Test",
            "문장과 영어 t",
            false
        ));
        assert!(super::like_contains("ab\u{ad}가", "b가", true));
        assert!(super::like_contains("가", "가", true));
        assert!(!super::like_contains("가\u{301}", "가", true));
    }

    #[test]
    fn datetime_queries_convert_z_as_numeric_zero_offset() {
        let zone = "America/New_York";
        for (mode, expected, serialized) in [
            (DateTimeMode::Local, vec![1], "2024-07-01T08:00:00-04:00"),
            (DateTimeMode::Utc, vec![], "2024-07-01T12:00:00Z"),
            (DateTimeMode::Unspecified, vec![], "2024-07-01T12:00:00"),
            (
                DateTimeMode::UnspecifiedLocal,
                vec![],
                "2024-07-01T12:00:00-04:00",
            ),
        ] {
            let mut table = DataTable::new();
            table.timezone = zone.into();
            table.add_column("when".into(), DataKind::DateTime, true);
            table.columns[1].date_time_mode = mode;
            let value = DateTimeValue::parse_xml("2024-07-01T12:00:00Z", mode, zone).unwrap();
            table
                .add_row(&[("when".into(), DataValue::DateTime(value))])
                .unwrap();
            for filter in [
                "[when] = '2024-07-01T12:00:00Z'",
                "[when] = '2024-07-01T12:00:00+00:00'",
                "'2024-07-01T12:00:00Z' = [when]",
                "[when] IN ('2024-07-01T12:00:00Z')",
                "[when] = CONVERT('2024-07-01T12:00:00Z', 'System.DateTime')",
            ] {
                assert_eq!(
                    table.select_ids(Some(filter), None).unwrap(),
                    expected,
                    "{mode:?} {filter}"
                );
            }
            assert_eq!(value.to_xml(mode, zone).as_deref(), Some(serialized));
        }
    }

    #[test]
    fn treats_ignorable_like_literals_as_empty_for_wildcards() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        for value in ["", "a", "\u{ad}", "\u{200b}", "a\u{ad}", "a\u{200b}"] {
            table
                .add_row(&[("Name".into(), DataValue::String(value.into()))])
                .unwrap();
        }
        for pattern in ["\u{ad}", "\u{200b}"] {
            assert_eq!(
                table
                    .select_ids(Some(&format!("Name LIKE '{pattern}%'")), None)
                    .unwrap(),
                vec![1, 2, 3, 4, 5, 6]
            );
            assert_eq!(
                table
                    .select_ids(Some(&format!("Name LIKE '%{pattern}'")), None)
                    .unwrap(),
                vec![1, 2, 3, 4, 5, 6]
            );
            assert_eq!(
                table
                    .select_ids(Some(&format!("Name LIKE '%{pattern}%'")), None)
                    .unwrap(),
                vec![1, 2, 3, 4, 5, 6]
            );
            assert_eq!(
                table
                    .select_ids(Some(&format!("Name LIKE '{pattern}'")), None)
                    .unwrap(),
                vec![1, 3, 4]
            );
        }
    }

    #[test]
    fn respects_grapheme_boundaries_for_like_wildcards() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        for value in ["👩‍🚀", "🇰🇷", "q\u{301}", "q", "👩", "🇰"] {
            table
                .add_row(&[("Name".into(), DataValue::String(value.into()))])
                .unwrap();
        }
        assert_eq!(
            table.select_ids(Some("Name LIKE '👩%'"), None).unwrap(),
            vec![5]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '🇰%'"), None).unwrap(),
            vec![6]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'q%'"), None).unwrap(),
            vec![4]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%🚀'"), None).unwrap(),
            vec![1]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%🇰%'"), None).unwrap(),
            vec![6]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%👩%'"), None).unwrap(),
            vec![5]
        );
        assert!(
            table
                .select_ids(Some("Name LIKE '%🚀%'"), None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn handles_controls_and_collation_expansions_outside_ascii_fast_path() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        for value in ["a\0b", "ab", "ffiX", "ﬃ", "ﬀ", "ff"] {
            table
                .add_row(&[("Name".into(), DataValue::String(value.into()))])
                .unwrap();
        }
        table.case_sensitive = false;
        assert_eq!(
            table.select_ids(Some("Name LIKE 'ab%'"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%ab%'"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'ﬃ%'"), None).unwrap(),
            vec![3, 4]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE '%ﬃ%'"), None).unwrap(),
            vec![3, 4]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'ﬀ%'"), None).unwrap(),
            vec![3, 5, 6]
        );
    }

    #[test]
    fn ignores_datatable_trailing_spaces_in_string_comparisons() {
        let mut table = DataTable::new();
        table.add_column("Name".into(), DataKind::String, true);
        table
            .add_row(&[("Name".into(), DataValue::String("value \u{3000}".into()))])
            .unwrap();
        assert_eq!(
            table.select_ids(Some("Name = 'value'"), None).unwrap(),
            vec![1]
        );
        assert_eq!(
            table.select_ids(Some("Name LIKE 'value'"), None).unwrap(),
            vec![1]
        );
    }

    #[test]
    fn rejects_unknown_filter_and_sort_syntax() {
        let mut table = DataTable::new();
        table.add_row(&[]).unwrap();
        assert!(table.select_ids(Some("missing = 1"), None).is_err());
        assert!(
            table
                .select_ids(Some("id / 0 = 2"), None)
                .unwrap()
                .is_empty()
        );
        assert!(table.select_ids(Some("id % 0 = 2"), None).is_err());
        assert!(
            table
                .select_ids(
                    Some("CONVERT('2023-02-29', 'System.DateTime') = CONVERT('2023-03-01', 'System.DateTime')"),
                    None,
                )
                .is_err()
        );
        assert!(
            table
                .select_ids(Some("id = 9223372036854775808"), None)
                .unwrap()
                .is_empty()
        );
        assert!(table.select_ids(Some("id = 'open"), None).is_err());
        assert!(table.select_ids(Some("[id = 1"), None).is_err());
        assert!(table.select_ids(None, Some("missing ASC")).is_err());
        assert!(table.select_ids(None, Some("id SIDEWAYS")).is_err());
    }

    #[test]
    fn sorts_bracketed_identifiers_with_spaces() {
        let mut table = DataTable::new();
        table.add_column("display name".into(), DataKind::String, true);
        table
            .add_row(&[("display name".into(), DataValue::String("Beta".into()))])
            .unwrap();
        table
            .add_row(&[("display name".into(), DataValue::String("Alpha".into()))])
            .unwrap();
        assert_eq!(
            table.select_ids(None, Some("[display name] ASC")).unwrap(),
            vec![2, 1]
        );
    }

    #[test]
    fn rejects_invalid_utf16_in_filter_and_sort_columns() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, true);
        table
            .add_row(&[(
                "name".into(),
                DataValue::String(EraString::from_utf16([0xd800])),
            )])
            .unwrap();
        assert!(matches!(
            table.select_ids(Some("name = 'value'"), None),
            Err(DataTableQueryError::Filter(message))
                if message.contains("invalid UTF-16")
        ));
        assert!(matches!(
            table.select_ids(None, Some("name ASC")),
            Err(DataTableQueryError::Sort(message))
                if message.contains("invalid UTF-16")
        ));
    }

    #[test]
    fn bounds_filter_size_and_nesting() {
        let mut table = DataTable::new();
        table.add_row(&[]).unwrap();
        let nested = format!("{}id = 1{}", "(".repeat(257), ")".repeat(257));
        assert!(table.select_ids(Some(&nested), None).is_err());
        let oversized = " ".repeat(MAX_DATA_TABLE_QUERY_BYTES + 1);
        assert!(table.select_ids(Some(&oversized), None).is_err());
    }

    #[test]
    fn selects_iif_branch_lazily_but_preserves_constant_errors() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::Int32, false);
        table.add_column("name".into(), DataKind::String, false);
        table
            .add_row(&[
                ("value".into(), DataValue::Int(1)),
                ("name".into(), DataValue::String("abc".into())),
            ])
            .unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some("IIF(value > 0, 1, CONVERT(name, 'System.Int32')) = 1"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert!(
            table
                .select_ids(Some("IIF(TRUE, 1, 1 % 0) = 1"), None)
                .is_err()
        );
    }

    #[test]
    fn prepares_constant_filters_on_empty_tables() {
        let mut table = DataTable::new();
        table.add_column("name".into(), DataKind::String, false);
        assert!(
            table
                .select_ids(Some("CONVERT('bad', 'System.Int32') = 1"), None)
                .is_err()
        );
        assert!(
            table
                .select_ids(
                    Some("IIF(TRUE, 1, CONVERT('bad', 'System.Int32')) = 1"),
                    None,
                )
                .is_err()
        );
        assert!(
            table
                .select_ids(Some("IIF(TRUE, 1, 1 % 0) = 1"), None)
                .is_err()
        );
        for filter in [
            "id = 1 AND CONVERT('bad', 'System.Int32') = 1",
            "id = 1 OR 1 % 0 = 0",
            "IIF(id = 1, 1, CONVERT('bad', 'System.Int32')) = 1",
            "IIF(id = 1, CONVERT('bad', 'System.Int32'), 1) = 1",
            "id = 1 AND IIF(TRUE, 1, CONVERT('bad', 'System.Int32')) = 1",
        ] {
            assert!(table.select_ids(Some(filter), None).is_err(), "{filter}");
        }
        assert_eq!(
            table
                .select_ids(
                    Some("IIF(name IS NULL, 1, CONVERT(name, 'System.Int32')) = 1"),
                    None,
                )
                .unwrap(),
            Vec::<i64>::new()
        );
    }

    #[test]
    fn converts_float_values_with_dotnet_string_and_decimal_forms() {
        let mut table = DataTable::new();
        table.add_column("single".into(), DataKind::Single, false);
        table
            .add_row(&[(
                "single".into(),
                DataValue::Single(Float32Value::new(1.2345678)),
            )])
            .unwrap();
        assert_eq!(
            table
                .select_ids(Some("CONVERT(1e20, 'System.String') = '1E+20'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("CONVERT(single, 'System.String') = '1.2345678'"), None)
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT(1.2345678901234567e0, 'System.Decimal') = 1.23456789012346"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(Some("CONVERT(1e-29, 'System.Decimal') = 0"), None)
                .unwrap(),
            vec![1]
        );
        for filter in [
            "CONVERT(CONVERT('-797725.0738990145', 'System.Double'), 'System.Decimal') = -797725.073899014",
            "CONVERT(CONVERT('7.753575750511875E-09', 'System.Double'), 'System.Decimal') = 0.00000000775357575051188",
            "CONVERT(CONVERT('1.2345678', 'System.Single'), 'System.Decimal') = 1.234568",
            "CONVERT(CONVERT('-0', 'System.Single'), 'System.String') = '-0'",
            "CONVERT(1e16, 'System.String') = '10000000000000000'",
        ] {
            assert_eq!(
                table.select_ids(Some(filter), None).unwrap(),
                vec![1],
                "{filter}"
            );
        }
        for filter in [
            "CONVERT(CONVERT('-797725.0738990145', 'System.Double'), 'System.Decimal') = -797725.073899015",
            "CONVERT(CONVERT('7.753575750511875E-09', 'System.Double'), 'System.Decimal') = 0.00000000775357575051187",
            "CONVERT(1e16, 'System.String') = '1E+16'",
        ] {
            assert!(
                table.select_ids(Some(filter), None).unwrap().is_empty(),
                "{filter}"
            );
        }
        assert_eq!(crate::data_table::format_single(1e9_f32), "1E+09");
        assert_eq!(crate::data_table::format_single(1e8_f32), "100000000");
        assert_eq!(crate::data_table::format_double(1e-5_f64), "1E-05");
        assert_eq!(crate::data_table::format_double(-1e-5_f64), "-1E-05");
        assert_eq!(crate::data_table::format_single(-0.0_f32), "-0");
        assert_eq!(crate::data_table::format_double(-0.0_f64), "-0");
        assert!(DecimalValue::from_binary_float(7.922816251426434e28, false).is_none());
        assert!(DecimalValue::from_binary_float(7.92281625142642e28, false).is_some());
    }

    #[test]
    fn converts_datetime_literals_with_extra_fraction_digits() {
        let mut table = DataTable::new();
        table.add_row(&[]).unwrap();
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT('2024-03-02T00:00:00.12345678', 'System.DateTime') = CONVERT('2024-03-02T00:00:00.1234568', 'System.DateTime')"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
        assert_eq!(
            table
                .select_ids(
                    Some("CONVERT('2024-03-02T00:00:00.00000005', 'System.DateTime') = CONVERT('2024-03-02T00:00:00.0000001', 'System.DateTime')"),
                    None,
                )
                .unwrap(),
            vec![1]
        );
    }
}
