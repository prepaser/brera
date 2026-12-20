use brera_model::VariableId;
use foldhash::HashMap;

pub trait VariableLayouts {
    fn layout(&self, id: VariableId, name: &str) -> Option<&crate::VariableLayout>;
    fn contains(&self, id: Option<VariableId>, name: &str) -> bool;
}

impl VariableLayouts for crate::NameMap<String, Box<crate::VariableLayout>> {
    fn layout(&self, _id: VariableId, name: &str) -> Option<&crate::VariableLayout> {
        self.get(name).map(Box::as_ref)
    }
    fn contains(&self, _id: Option<VariableId>, name: &str) -> bool {
        self.contains_key(name)
    }
}

impl VariableLayouts for Vec<crate::VariableLayout> {
    fn layout(&self, id: VariableId, _name: &str) -> Option<&crate::VariableLayout> {
        self.get(id as usize)
    }
    fn contains(&self, id: Option<VariableId>, _name: &str) -> bool {
        id.is_some_and(|id| (id as usize) < self.len())
    }
}

pub type ResolvedIndexNames = HashMap<(VariableId, usize), HashMap<String, i64>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExprBindingOptions {
    pub ignore_case: bool,
    pub function_ignore_case: bool,
    pub allow_full_space: bool,
    pub system_no_target: bool,
    pub compat_rand: bool,
    pub translations_enabled: bool,
    pub escaped_utf16: bool,
    pub expand_triple_symbols: bool,
}

impl Default for ExprBindingOptions {
    fn default() -> Self {
        Self {
            ignore_case: true,
            function_ignore_case: true,
            allow_full_space: true,
            system_no_target: false,
            compat_rand: false,
            translations_enabled: false,
            escaped_utf16: false,
            expand_triple_symbols: true,
        }
    }
}

mod compiler;
mod lexer;

pub(crate) use lexer::lexically_valid_fragment;

pub use brera_model::{
    ArrayAggregate, ArrayAggregateExpr, ArrayCountExpr, ArrayFindExpr, ArrayMultiSortExExpr,
    ArrayPredicate, BinaryOp, BinaryRightFirstExpr, BuiltinColorMatrixExpr, BuiltinExpr,
    CharacterFindExpr, DataTableColumnNamesExpr, DataTableRowPairsExpr, DataTableRowRemoveExpr,
    DataTableRowWriteExpr, DataTableSelectExpr, DataTableToXmlExpr, DynamicMethodExpr,
    DynamicVarSetExpr, DynamicVariableExpr, DynamicVariableOperation, EnumerateFilesExpr,
    EnumerateNamesExpr, ExprOp, FormatExpr, FunctionExpr, GetNumExpr, IndexedExpr, MapGetKeysExpr,
    MutateExpr, NameMatch, NameRegistry, RegexMatchExpr, ReplaceExpr, StringJoinExpr, TernaryExpr,
    UnaryOp, XmlAddExpr, XmlGetExpr, XmlRemoveExpr, XmlReplaceExpr, XmlSetExpr,
    visit_builtin_calls, visit_function_calls,
};

pub(crate) use brera_model::__internal::visit_variable_references;
pub use brera_model::ExprCode;
pub use compiler::ExprCompiler;

// NUL is illegal in identifiers. Escape it in dynamic sources so the parser
// can carry isolated UTF-16 units through quoted strings and FORM literals.
pub fn dynamic_source(value: &crate::Value) -> String {
    let crate::Value::Text(crate::EraString::Utf16(units)) = value else {
        let text = value.as_string();
        return if text.contains('\0') {
            text.replace('\0', "\0\0")
        } else {
            text
        };
    };
    let mut text = String::with_capacity(units.len());
    for unit in char::decode_utf16(units.iter().copied()) {
        match unit {
            Ok('\0') => text.push_str("\0\0"),
            Ok(ch) => text.push(ch),
            Err(error) => {
                text.push('\0');
                text.push(char::from_u32(u32::from(error.unpaired_surrogate()) + 0x800).unwrap());
            }
        }
    }
    text
}

pub(crate) fn utf16_payload(units: &[u16]) -> String {
    let len = units.len() * 4;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut payload = String::with_capacity(len);
    for unit in units.iter().copied() {
        for shift in [12, 8, 4, 0] {
            payload.push(char::from(HEX[((unit >> shift) & 15) as usize]));
        }
    }
    payload
}

pub(crate) fn string_op(
    strings: &mut crate::Interner,
    text: &str,
    escaped: bool,
    translate: bool,
) -> ExprOp {
    let id = if escaped && text.contains('\0') {
        let mut input = text.encode_utf16();
        let mut units = Vec::with_capacity(text.len());
        while let Some(unit) = input.next() {
            units.push(if unit == 0 {
                match input.next() {
                    Some(next @ 0xe000..=0xe7ff) => next - 0x800,
                    _ => 0,
                }
            } else {
                unit
            });
        }
        match String::from_utf16(&units) {
            Ok(value) => strings.intern(&value),
            Err(_) => return ExprOp::Utf16String(strings.intern(utf16_payload(&units))),
        }
    } else {
        strings.intern(text)
    };
    if translate {
        ExprOp::LiteralString(id)
    } else {
        ExprOp::String(id)
    }
}
