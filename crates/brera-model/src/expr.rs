use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::{VariableId, VariableTarget};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
    Pos,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    LogicalAnd,
    LogicalOr,
    LogicalXor,
    LogicalNand,
    LogicalNor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArrayAggregate {
    Sum,
    Maximum,
    Minimum,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArrayPredicate {
    Match,
    InRange,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DynamicVariableOperation {
    GetInteger,
    GetString,
    Set,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NameMatch {
    BeginsWith,
    EndsWith,
    Contains,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NameRegistry {
    Function,
    Macro,
    Variable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlGetExpr {
    pub by_name: bool,
    pub source: ExprCode,
    pub path: ExprCode,
    pub output_argument: Option<ExprCode>,
    pub output_variable: Option<VariableId>,
    pub output_style: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlSetExpr {
    pub by_name: bool,
    pub source: ExprCode,
    pub source_target: Option<VariableTarget>,
    pub path: ExprCode,
    pub value: ExprCode,
    pub set_all: Option<ExprCode>,
    pub style: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlRemoveExpr {
    pub by_name: bool,
    pub attribute: bool,
    pub source: ExprCode,
    pub source_target: Option<VariableTarget>,
    pub path: ExprCode,
    pub set_all: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlAddExpr {
    pub by_name: bool,
    pub attribute: bool,
    pub source: ExprCode,
    pub source_target: Option<VariableTarget>,
    pub path: ExprCode,
    pub payload: ExprCode,
    pub attribute_value: Option<ExprCode>,
    pub method: Option<ExprCode>,
    pub set_all: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmlReplaceExpr {
    pub by_name: bool,
    pub whole_document: bool,
    pub source: ExprCode,
    pub source_target: Option<VariableTarget>,
    pub path: Option<ExprCode>,
    pub replacement: ExprCode,
    pub set_all: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrayCountExpr {
    pub predicate: ArrayPredicate,
    pub target: VariableTarget,
    pub value: ExprCode,
    pub upper: Option<ExprCode>,
    pub start: Option<ExprCode>,
    pub end: Option<ExprCode>,
    pub across_characters: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterFindExpr {
    pub target: VariableTarget,
    pub value: ExprCode,
    pub start: Option<ExprCode>,
    pub end: Option<ExprCode>,
    pub last: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrayFindExpr {
    pub target: VariableTarget,
    pub value: ExprCode,
    pub start: Option<ExprCode>,
    pub end: Option<ExprCode>,
    pub complete: Option<ExprCode>,
    pub last: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicVarSetExpr {
    pub name: ExprCode,
    pub value: Option<ExprCode>,
    pub set_all_dimensions: Option<ExprCode>,
    pub start: Option<ExprCode>,
    pub end: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrayAggregateExpr {
    pub operation: ArrayAggregate,
    pub target: VariableTarget,
    pub start: Option<ExprCode>,
    pub end: Option<ExprCode>,
    pub across_characters: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StringJoinExpr {
    pub target: VariableTarget,
    pub delimiter: Option<ExprCode>,
    pub start: Option<ExprCode>,
    pub count: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableSelectExpr {
    pub name: ExprCode,
    pub filter: Option<ExprCode>,
    pub sort: Option<ExprCode>,
    pub output: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceExpr {
    pub source: ExprCode,
    pub pattern: ExprCode,
    pub replacement: ExprCode,
    pub replacement_variable: Option<VariableId>,
    pub mode: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegexMatchExpr {
    pub source: ExprCode,
    pub pattern: ExprCode,
    pub output: Option<ExprCode>,
    pub group_count: Option<VariableTarget>,
    pub matches: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicMethodExpr {
    pub string_result: bool,
    pub name: ExprCode,
    pub fallback: Option<ExprCode>,
    pub arguments: Vec<Option<ExprCode>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrayMultiSortExExpr {
    pub key: ExprCode,
    pub key_variable: Option<VariableId>,
    pub arrays: VariableId,
    pub ascending: Option<ExprCode>,
    pub fixed_length: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapGetKeysExpr {
    pub name: ExprCode,
    pub output: Option<VariableTarget>,
    pub do_output: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableRowWriteExpr {
    pub set: bool,
    pub name: ExprCode,
    pub id: Option<ExprCode>,
    pub columns: VariableId,
    pub values: VariableId,
    pub count: ExprCode,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableRowPairsExpr {
    pub set: bool,
    pub name: ExprCode,
    pub id: Option<ExprCode>,
    pub pairs: Vec<(ExprCode, Option<ExprCode>)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnumerateNamesExpr {
    pub registry: NameRegistry,
    pub operation: NameMatch,
    pub keyword: ExprCode,
    pub output: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnumerateFilesExpr {
    pub directory: ExprCode,
    pub pattern: Option<ExprCode>,
    pub recursive: Option<ExprCode>,
    pub output: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutateExpr {
    pub target: VariableTarget,
    pub delta: i64,
    pub postfix: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinColorMatrixExpr {
    pub builtin: u32,
    pub arguments: Vec<ExprCode>,
    pub matrix: VariableTarget,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetNumExpr {
    pub variable: VariableId,
    pub key: ExprCode,
    pub dimension: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableRowRemoveExpr {
    pub name: ExprCode,
    pub ids: VariableId,
    pub count: ExprCode,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicVariableExpr {
    pub operation: DynamicVariableOperation,
    pub name: ExprCode,
    pub value: Option<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatExpr {
    pub value: ExprCode,
    pub width: ExprCode,
    pub left: bool,
    #[serde(default)]
    pub translate_all: bool,
    #[serde(default)]
    pub numeric: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TernaryExpr {
    pub yes: ExprCode,
    pub no: ExprCode,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryRightFirstExpr {
    pub operation: BinaryOp,
    pub left: ExprCode,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedExpr {
    pub variable: VariableId,
    pub indices: Vec<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinExpr {
    pub builtin: u32,
    pub arguments: Vec<ExprCode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableColumnNamesExpr {
    pub name: ExprCode,
    pub output: Option<VariableId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataTableToXmlExpr {
    pub name: ExprCode,
    pub schema_output: Option<VariableTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionExpr {
    pub function: u32,
    pub arguments: Vec<Option<ExprCode>>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", content = "arg", rename_all = "camelCase")]
pub enum ExprOp {
    Int(i64),
    String(u32),
    LiteralString(u32),
    Utf16String(u32),
    Load(VariableId),
    LoadIndexed(Box<IndexedExpr>),
    Mutate(Box<MutateExpr>),
    BuiltinColorMatrix(Box<BuiltinColorMatrixExpr>),
    Builtin(Box<BuiltinExpr>),
    GetNum(Box<GetNumExpr>),
    ArrayMultiSort(Box<Vec<VariableId>>),
    ArrayMultiSortEx(Box<ArrayMultiSortExExpr>),
    ArrayAggregate(Box<ArrayAggregateExpr>),
    StringJoin(Box<StringJoinExpr>),
    MapGetKeys(Box<MapGetKeysExpr>),
    DataTableSelect(Box<DataTableSelectExpr>),
    DataTableColumnNames(Box<DataTableColumnNamesExpr>),
    DataTableRowWrite(Box<DataTableRowWriteExpr>),
    DataTableRowPairs(Box<DataTableRowPairsExpr>),
    DataTableRowRemove(Box<DataTableRowRemoveExpr>),
    DataTableToXml(Box<DataTableToXmlExpr>),
    XmlGet(Box<XmlGetExpr>),
    XmlSet(Box<XmlSetExpr>),
    XmlRemove(Box<XmlRemoveExpr>),
    XmlAdd(Box<XmlAddExpr>),
    XmlReplace(Box<XmlReplaceExpr>),
    Replace(Box<ReplaceExpr>),
    RegexMatch(Box<RegexMatchExpr>),
    ArrayCount(Box<ArrayCountExpr>),
    CharacterFind(Box<CharacterFindExpr>),
    ArrayFind(Box<ArrayFindExpr>),
    DynamicVariable(Box<DynamicVariableExpr>),
    DynamicVarSet(Box<DynamicVarSetExpr>),
    DynamicMethod(Box<DynamicMethodExpr>),
    EnumerateNames(Box<EnumerateNamesExpr>),
    EnumerateFiles(Box<EnumerateFilesExpr>),
    Function(Box<FunctionExpr>),
    Format(Box<FormatExpr>),
    TranslateAll { explicit_width: bool },
    LogicalAnd(Box<ExprCode>),
    LogicalOr(Box<ExprCode>),
    LogicalNand(Box<ExprCode>),
    LogicalNor(Box<ExprCode>),
    Ternary(Box<TernaryExpr>),
    BinaryRightFirst(Box<BinaryRightFirstExpr>),
    Unary(UnaryOp),
    Binary(BinaryOp),
}

pub type ExprCode = SmallVec<[ExprOp; 1]>;

pub fn utf16_string_units(value: &str) -> Option<impl Iterator<Item = u16> + Clone + '_> {
    let bytes = value.as_bytes();
    if !bytes.len().is_multiple_of(4)
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
    {
        return None;
    }
    let units = bytes.chunks_exact(4).map(|chunk| {
        chunk.iter().fold(0_u16, |value, byte| {
            (value << 4)
                | u16::from(if *byte <= b'9' {
                    *byte - b'0'
                } else {
                    *byte - b'a' + 10
                })
        })
    });
    if !char::decode_utf16(units.clone()).any(|value| value.is_err()) {
        return None;
    }
    Some(units)
}

#[derive(Clone, Copy)]
pub enum DynamicMethodTraversal {
    All,
    Fallback,
    Arguments,
    Neither,
}

pub enum FunctionCall<'a> {
    Static(u32),
    Dynamic(&'a DynamicMethodExpr),
}

enum ExprCall<'a> {
    Dynamic(&'a DynamicMethodExpr),
    Builtin(u32),
    Function(u32),
    Variable(VariableId),
}

pub fn visit_variable_references(code: &ExprCode, visitor: &mut impl FnMut(VariableId)) {
    visit_expr(code, &mut |call| {
        if let ExprCall::Variable(variable) = call {
            visitor(variable);
        }
        DynamicMethodTraversal::All
    });
}

pub fn visit_builtin_calls(code: &ExprCode, visitor: &mut impl FnMut(u32)) {
    visit_expr(code, &mut |call| {
        if let ExprCall::Builtin(id) = call {
            visitor(id);
        }
        DynamicMethodTraversal::All
    });
}

pub fn visit_function_calls(code: &ExprCode, visitor: &mut impl FnMut(u32)) {
    visit_function_calls_with(code, &mut |call| {
        if let FunctionCall::Static(id) = call {
            visitor(id);
        }
        DynamicMethodTraversal::All
    });
}

pub fn visit_function_calls_with(
    code: &ExprCode,
    visitor: &mut impl FnMut(FunctionCall<'_>) -> DynamicMethodTraversal,
) {
    visit_expr(code, &mut |call| match call {
        ExprCall::Function(id) => visitor(FunctionCall::Static(id)),
        ExprCall::Dynamic(method) => visitor(FunctionCall::Dynamic(method)),
        _ => DynamicMethodTraversal::All,
    });
}

fn visit_expr(code: &ExprCode, visitor: &mut dyn FnMut(ExprCall<'_>) -> DynamicMethodTraversal) {
    fn builtin(name: &str, visitor: &mut dyn FnMut(ExprCall<'_>) -> DynamicMethodTraversal) {
        visitor(ExprCall::Builtin(
            crate::builtin(name).expect("builtin registry entry").id,
        ));
    }
    fn target(
        value: &VariableTarget,
        visitor: &mut dyn FnMut(ExprCall<'_>) -> DynamicMethodTraversal,
    ) {
        visitor(ExprCall::Variable(value.variable));
        for index in &value.indices {
            visit_expr(index, visitor);
        }
    }
    fn metadata_target(
        value: &VariableTarget,
        visitor: &mut dyn FnMut(ExprCall<'_>) -> DynamicMethodTraversal,
    ) {
        visitor(ExprCall::Variable(value.variable));
        for index in &value.indices {
            visit_variable_references(index, &mut |variable| {
                visitor(ExprCall::Variable(variable));
            });
        }
    }
    fn optional(
        value: &Option<ExprCode>,
        visitor: &mut dyn FnMut(ExprCall<'_>) -> DynamicMethodTraversal,
    ) {
        if let Some(value) = value {
            visit_expr(value, visitor);
        }
    }
    for op in code {
        match op {
            ExprOp::Builtin(expression) => {
                visitor(ExprCall::Builtin(expression.builtin));
                for argument in &expression.arguments {
                    visit_expr(argument, visitor);
                }
            }
            ExprOp::LoadIndexed(expression) => {
                visitor(ExprCall::Variable(expression.variable));
                for index in &expression.indices {
                    visit_expr(index, visitor);
                }
            }
            ExprOp::Mutate(value) => target(&value.target, visitor),
            ExprOp::BuiltinColorMatrix(value) => {
                let BuiltinColorMatrixExpr {
                    builtin,
                    arguments,
                    matrix,
                } = value.as_ref();
                visitor(ExprCall::Builtin(*builtin));
                for argument in arguments {
                    visit_expr(argument, visitor);
                }
                target(matrix, visitor);
            }
            ExprOp::GetNum(value) => {
                let GetNumExpr {
                    variable,
                    key,
                    dimension,
                } = value.as_ref();
                builtin("GETNUM", visitor);
                visitor(ExprCall::Variable(*variable));
                visit_expr(key, visitor);
                optional(dimension, visitor);
            }
            ExprOp::ArrayMultiSort(variables) => {
                builtin("ARRAYMSORT", visitor);
                for variable in variables.iter() {
                    visitor(ExprCall::Variable(*variable));
                }
            }
            ExprOp::ArrayMultiSortEx(value) => {
                let ArrayMultiSortExExpr {
                    key,
                    key_variable,
                    arrays,
                    ascending,
                    fixed_length,
                    ..
                } = value.as_ref();
                builtin("ARRAYMSORTEX", visitor);
                if let Some(variable) = key_variable {
                    visitor(ExprCall::Variable(*variable));
                }
                visitor(ExprCall::Variable(*arrays));
                visit_expr(key, visitor);
                optional(ascending, visitor);
                optional(fixed_length, visitor);
            }
            ExprOp::ArrayAggregate(value) => {
                let ArrayAggregateExpr {
                    target: value,
                    start,
                    end,
                    operation,
                    across_characters,
                } = value.as_ref();
                let name = match (operation, across_characters) {
                    (ArrayAggregate::Sum, false) => "SUMARRAY",
                    (ArrayAggregate::Sum, true) => "SUMCARRAY",
                    (ArrayAggregate::Maximum, false) => "MAXARRAY",
                    (ArrayAggregate::Maximum, true) => "MAXCARRAY",
                    (ArrayAggregate::Minimum, false) => "MINARRAY",
                    (ArrayAggregate::Minimum, true) => "MINCARRAY",
                };
                builtin(name, visitor);
                target(value, visitor);
                optional(start, visitor);
                optional(end, visitor);
            }
            ExprOp::StringJoin(value) => {
                let StringJoinExpr {
                    target: value,
                    delimiter,
                    start,
                    count,
                } = value.as_ref();
                builtin("STRJOIN", visitor);
                target(value, visitor);
                optional(delimiter, visitor);
                optional(start, visitor);
                optional(count, visitor);
            }
            ExprOp::MapGetKeys(value) => {
                let MapGetKeysExpr {
                    name,
                    output,
                    do_output,
                    ..
                } = value.as_ref();
                builtin("MAP_GETKEYS", visitor);
                visit_expr(name, visitor);
                if let Some(output) = output {
                    target(output, visitor);
                }
                optional(do_output, visitor);
            }
            ExprOp::DataTableSelect(value) => {
                let DataTableSelectExpr {
                    name,
                    filter,
                    sort,
                    output,
                } = value.as_ref();
                builtin("DT_SELECT", visitor);
                visit_expr(name, visitor);
                optional(filter, visitor);
                optional(sort, visitor);
                if let Some(output) = output {
                    target(output, visitor);
                }
            }
            ExprOp::DataTableColumnNames(expression) => {
                builtin("DT_COLUMN_NAMES", visitor);
                visit_expr(&expression.name, visitor);
                if let Some(output) = expression.output {
                    visitor(ExprCall::Variable(output));
                }
            }
            ExprOp::DataTableRowWrite(value) => {
                let DataTableRowWriteExpr {
                    set,
                    name,
                    id,
                    columns,
                    values,
                    count,
                    ..
                } = value.as_ref();
                builtin(if *set { "DT_ROW_SET" } else { "DT_ROW_ADD" }, visitor);
                visitor(ExprCall::Variable(*columns));
                visitor(ExprCall::Variable(*values));
                visit_expr(name, visitor);
                optional(id, visitor);
                visit_expr(count, visitor);
            }
            ExprOp::DataTableRowPairs(value) => {
                let DataTableRowPairsExpr {
                    set,
                    name,
                    id,
                    pairs,
                } = value.as_ref();
                builtin(if *set { "DT_ROW_SET" } else { "DT_ROW_ADD" }, visitor);
                visit_expr(name, visitor);
                optional(id, visitor);
                for (column, value) in pairs {
                    visit_expr(column, visitor);
                    optional(value, visitor);
                }
            }
            ExprOp::DataTableRowRemove(value) => {
                let DataTableRowRemoveExpr { name, ids, count } = value.as_ref();
                builtin("DT_ROW_REMOVE", visitor);
                visitor(ExprCall::Variable(*ids));
                visit_expr(name, visitor);
                visit_expr(count, visitor);
            }
            ExprOp::DataTableToXml(expression) => {
                builtin("DT_TOXML", visitor);
                visit_expr(&expression.name, visitor);
                if let Some(output) = &expression.schema_output {
                    target(output, visitor);
                }
            }
            ExprOp::XmlGet(value) => {
                let XmlGetExpr {
                    by_name,
                    source,
                    path,
                    output_argument,
                    output_variable,
                    output_style,
                    ..
                } = value.as_ref();
                builtin(
                    if *by_name {
                        "XML_GET_BYNAME"
                    } else {
                        "XML_GET"
                    },
                    visitor,
                );
                visit_expr(source, visitor);
                visit_expr(path, visitor);
                if let Some(output) = output_variable {
                    visitor(ExprCall::Variable(*output));
                }
                optional(output_argument, visitor);
                optional(output_style, visitor);
            }
            ExprOp::XmlSet(value) => {
                let XmlSetExpr {
                    by_name,
                    source,
                    source_target,
                    path,
                    value,
                    set_all,
                    style,
                    ..
                } = value.as_ref();
                builtin(
                    if *by_name {
                        "XML_SET_BYNAME"
                    } else {
                        "XML_SET"
                    },
                    visitor,
                );
                visit_expr(source, visitor);
                if let Some(source) = source_target {
                    metadata_target(source, visitor);
                }
                visit_expr(path, visitor);
                visit_expr(value, visitor);
                optional(set_all, visitor);
                optional(style, visitor);
            }
            ExprOp::XmlRemove(value) => {
                let XmlRemoveExpr {
                    by_name,
                    attribute,
                    source,
                    source_target,
                    path,
                    set_all,
                    ..
                } = value.as_ref();
                builtin(
                    match (*attribute, *by_name) {
                        (false, false) => "XML_REMOVENODE",
                        (false, true) => "XML_REMOVENODE_BYNAME",
                        (true, false) => "XML_REMOVEATTRIBUTE",
                        (true, true) => "XML_REMOVEATTRIBUTE_BYNAME",
                    },
                    visitor,
                );
                visit_expr(source, visitor);
                if let Some(source) = source_target {
                    metadata_target(source, visitor);
                }
                visit_expr(path, visitor);
                optional(set_all, visitor);
            }
            ExprOp::XmlAdd(value) => {
                let XmlAddExpr {
                    by_name,
                    attribute,
                    source,
                    source_target,
                    path,
                    payload,
                    attribute_value,
                    method,
                    set_all,
                    ..
                } = value.as_ref();
                builtin(
                    match (*attribute, *by_name) {
                        (false, false) => "XML_ADDNODE",
                        (false, true) => "XML_ADDNODE_BYNAME",
                        (true, false) => "XML_ADDATTRIBUTE",
                        (true, true) => "XML_ADDATTRIBUTE_BYNAME",
                    },
                    visitor,
                );
                visit_expr(source, visitor);
                if let Some(source) = source_target {
                    metadata_target(source, visitor);
                }
                visit_expr(path, visitor);
                visit_expr(payload, visitor);
                optional(attribute_value, visitor);
                optional(method, visitor);
                optional(set_all, visitor);
            }
            ExprOp::XmlReplace(value) => {
                let XmlReplaceExpr {
                    by_name,
                    source,
                    source_target,
                    path,
                    replacement,
                    set_all,
                    ..
                } = value.as_ref();
                builtin(
                    if *by_name {
                        "XML_REPLACE_BYNAME"
                    } else {
                        "XML_REPLACE"
                    },
                    visitor,
                );
                visit_expr(source, visitor);
                if let Some(source) = source_target {
                    metadata_target(source, visitor);
                }
                optional(path, visitor);
                visit_expr(replacement, visitor);
                optional(set_all, visitor);
            }
            ExprOp::Replace(value) => {
                let ReplaceExpr {
                    source,
                    pattern,
                    replacement,
                    replacement_variable,
                    mode,
                    ..
                } = value.as_ref();
                builtin("REPLACE", visitor);
                visit_expr(source, visitor);
                visit_expr(pattern, visitor);
                visit_expr(replacement, visitor);
                if let Some(variable) = replacement_variable {
                    visitor(ExprCall::Variable(*variable));
                }
                optional(mode, visitor);
            }
            ExprOp::RegexMatch(value) => {
                let RegexMatchExpr {
                    source,
                    pattern,
                    output,
                    group_count,
                    matches,
                } = value.as_ref();
                builtin("REGEXPMATCH", visitor);
                visit_expr(source, visitor);
                visit_expr(pattern, visitor);
                optional(output, visitor);
                if let Some(value) = group_count {
                    target(value, visitor);
                }
                if let Some(value) = matches {
                    target(value, visitor);
                }
            }
            ExprOp::ArrayCount(value) => {
                let ArrayCountExpr {
                    target: value,
                    value: needle,
                    upper,
                    start,
                    end,
                    predicate,
                    across_characters,
                } = value.as_ref();
                builtin(
                    match (predicate, across_characters) {
                        (ArrayPredicate::Match, false) => "MATCH",
                        (ArrayPredicate::Match, true) => "CMATCH",
                        (ArrayPredicate::InRange, false) => "INRANGEARRAY",
                        (ArrayPredicate::InRange, true) => "INRANGECARRAY",
                    },
                    visitor,
                );
                target(value, visitor);
                visit_expr(needle, visitor);
                optional(upper, visitor);
                optional(start, visitor);
                optional(end, visitor);
            }
            ExprOp::ArrayFind(value) => {
                let ArrayFindExpr {
                    target: value,
                    value: needle,
                    start,
                    end,
                    complete: upper,
                    last,
                } = value.as_ref();
                builtin(
                    if *last {
                        "FINDLASTELEMENT"
                    } else {
                        "FINDELEMENT"
                    },
                    visitor,
                );
                target(value, visitor);
                visit_expr(needle, visitor);
                optional(upper, visitor);
                optional(start, visitor);
                optional(end, visitor);
            }
            ExprOp::CharacterFind(value) => {
                let CharacterFindExpr {
                    last,
                    target: value,
                    value: needle,
                    start,
                    end,
                    ..
                } = value.as_ref();
                builtin(if *last { "FINDLASTCHARA" } else { "FINDCHARA" }, visitor);
                target(value, visitor);
                visit_expr(needle, visitor);
                optional(start, visitor);
                optional(end, visitor);
            }
            ExprOp::DynamicVariable(value) => {
                let DynamicVariableExpr {
                    operation,
                    name,
                    value,
                } = value.as_ref();
                builtin(
                    match operation {
                        DynamicVariableOperation::GetInteger => "GETVAR",
                        DynamicVariableOperation::GetString => "GETVARS",
                        DynamicVariableOperation::Set => "SETVAR",
                    },
                    visitor,
                );
                visit_expr(name, visitor);
                optional(value, visitor);
            }
            ExprOp::DynamicVarSet(value) => {
                let DynamicVarSetExpr {
                    name,
                    value,
                    set_all_dimensions,
                    start,
                    end,
                } = value.as_ref();
                builtin("VARSETEX", visitor);
                visit_expr(name, visitor);
                optional(value, visitor);
                optional(set_all_dimensions, visitor);
                optional(start, visitor);
                optional(end, visitor);
            }
            ExprOp::DynamicMethod(value) => {
                let DynamicMethodExpr {
                    string_result,
                    name,
                    fallback,
                    arguments,
                    ..
                } = value.as_ref();
                builtin(
                    if *string_result {
                        "GETMETHS"
                    } else {
                        "GETMETH"
                    },
                    visitor,
                );
                visit_expr(name, visitor);
                let branches = visitor(ExprCall::Dynamic(value));
                if matches!(
                    branches,
                    DynamicMethodTraversal::All | DynamicMethodTraversal::Fallback
                ) {
                    optional(fallback, visitor);
                }
                if matches!(
                    branches,
                    DynamicMethodTraversal::All | DynamicMethodTraversal::Arguments
                ) {
                    for argument in arguments.iter().flatten() {
                        visit_expr(argument, visitor);
                    }
                }
            }
            ExprOp::EnumerateNames(value) => {
                let EnumerateNamesExpr {
                    registry,
                    operation,
                    keyword,
                    output,
                } = value.as_ref();
                let prefix = match registry {
                    NameRegistry::Function => "ENUMFUNC",
                    NameRegistry::Macro => "ENUMMACRO",
                    NameRegistry::Variable => "ENUMVAR",
                };
                let suffix = match operation {
                    NameMatch::BeginsWith => "BEGINSWITH",
                    NameMatch::EndsWith => "ENDSWITH",
                    NameMatch::Contains => "WITH",
                };
                builtin(&format!("{prefix}{suffix}"), visitor);
                visit_expr(keyword, visitor);
                if let Some(output) = output {
                    target(output, visitor);
                }
            }
            ExprOp::EnumerateFiles(value) => {
                let EnumerateFilesExpr {
                    directory,
                    pattern,
                    recursive,
                    output,
                } = value.as_ref();
                builtin("ENUMFILES", visitor);
                visit_expr(directory, visitor);
                optional(pattern, visitor);
                optional(recursive, visitor);
                if let Some(output) = output {
                    target(output, visitor);
                }
            }
            ExprOp::Function(expression) => {
                visitor(ExprCall::Function(expression.function));
                for argument in expression.arguments.iter().flatten() {
                    visit_expr(argument, visitor);
                }
            }
            ExprOp::Format(value) => {
                let FormatExpr { value, width, .. } = value.as_ref();
                visit_expr(value, visitor);
                visit_expr(width, visitor);
            }
            ExprOp::TranslateAll { .. } => {}
            ExprOp::LogicalAnd(value)
            | ExprOp::LogicalOr(value)
            | ExprOp::LogicalNand(value)
            | ExprOp::LogicalNor(value) => {
                visit_expr(value, visitor);
            }
            ExprOp::Ternary(value) => {
                let TernaryExpr { yes, no } = value.as_ref();
                visit_expr(yes, visitor);
                visit_expr(no, visitor);
            }
            ExprOp::BinaryRightFirst(expression) => {
                visit_expr(&expression.left, visitor);
            }
            ExprOp::Int(_)
            | ExprOp::String(_)
            | ExprOp::LiteralString(_)
            | ExprOp::Utf16String(_) => {}
            ExprOp::Load(variable) => {
                visitor(ExprCall::Variable(*variable));
            }
            ExprOp::Unary(_) | ExprOp::Binary(_) => {}
        }
    }
}

#[cfg(test)]
mod variable_reference_tests {
    use super::*;

    #[test]
    fn visits_mutation_and_specialized_variable_references() {
        let code: ExprCode = smallvec::smallvec![
            ExprOp::Mutate(Box::new(MutateExpr {
                target: VariableTarget {
                    variable: 2,
                    indices: vec![smallvec::smallvec![ExprOp::Load(7)]]
                },
                delta: 1,
                postfix: false,
            })),
            ExprOp::GetNum(Box::new(GetNumExpr {
                variable: 11,
                key: smallvec::smallvec![ExprOp::Int(0)],
                dimension: None
            })),
            ExprOp::DataTableRowRemove(Box::new(DataTableRowRemoveExpr {
                name: smallvec::smallvec![ExprOp::Int(0)],
                ids: 13,
                count: smallvec::smallvec![ExprOp::Int(1)]
            })),
        ];
        let mut found = Vec::new();
        visit_variable_references(&code, &mut |id| found.push(id));
        assert_eq!(found, [2, 7, 11, 13]);
    }
}
