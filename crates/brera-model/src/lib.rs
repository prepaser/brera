#![forbid(unsafe_code)]

pub const MAX_COMPILE_INSTRUCTIONS: usize = 8_000_000;

mod builtin;
mod compatibility_generated;
mod config;
mod diagnostic;
mod expr;
mod hotkey;
mod identifier;
mod layout;
mod program;
mod project_data;
mod syntax;
mod temporary;
mod translation;
mod value;
mod variable;
mod verifier;

pub use brera_string::EraString;
pub use builtin::*;
pub use compatibility_generated::*;
pub use config::*;
pub use diagnostic::*;
pub use expr::{
    ArrayAggregate, ArrayAggregateExpr, ArrayCountExpr, ArrayFindExpr, ArrayMultiSortExExpr,
    ArrayPredicate, BinaryOp, BinaryRightFirstExpr, BuiltinColorMatrixExpr, BuiltinExpr,
    CharacterFindExpr, DataTableColumnNamesExpr, DataTableRowPairsExpr, DataTableRowRemoveExpr,
    DataTableRowWriteExpr, DataTableSelectExpr, DataTableToXmlExpr, DynamicMethodExpr,
    DynamicMethodTraversal, DynamicVarSetExpr, DynamicVariableExpr, DynamicVariableOperation,
    EnumerateFilesExpr, EnumerateNamesExpr, ExprCode, ExprOp, FormatExpr, FunctionCall,
    FunctionExpr, GetNumExpr, IndexedExpr, MapGetKeysExpr, MutateExpr, NameMatch, NameRegistry,
    RegexMatchExpr, ReplaceExpr, StringJoinExpr, TernaryExpr, UnaryOp, XmlAddExpr, XmlGetExpr,
    XmlRemoveExpr, XmlReplaceExpr, XmlSetExpr, visit_builtin_calls, visit_function_calls,
    visit_function_calls_with,
};
pub use hotkey::*;
pub use layout::*;
pub use program::*;
pub use project_data::*;
pub use syntax::*;
pub use temporary::*;
pub use translation::*;
pub use value::*;
pub use variable::{VARIABLES, VariableRegistrySpec, variable, variable_exact};
pub use verifier::{has_invalid_expression_type, infer_expression_type, verify};

#[doc(hidden)]
pub mod __internal {
    pub use crate::expr::utf16_string_units;
    pub use crate::expr::visit_variable_references;
    pub use crate::identifier::{key, key_preserving_whitespace};
    pub use crate::variable::ENUMERABLE_VARIABLES;
    pub use crate::variable::qualified_local_layout;
    pub use crate::verifier::{
        ExpressionTypeInfo, MAX_EXPRESSION_DEPTH, infer_expression_type_with,
    };
    pub const INSTRUCTION_CHUNK_SIZE: usize = crate::program::INSTRUCTION_CHUNK_SIZE;

    pub fn hotkey_span(instruction: &crate::HotkeyInstruction) -> crate::Span {
        instruction.span()
    }

    pub fn instruction_store_from_chunks(
        chunks: Vec<Vec<crate::Instruction>>,
    ) -> crate::InstructionStore {
        crate::InstructionStore::from_chunks(chunks)
    }
}
