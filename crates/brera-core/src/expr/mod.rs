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
