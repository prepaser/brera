#![forbid(unsafe_code)]

pub const COMPILER_SEMANTIC_VERSION: u32 = 5;

use brera_model::__internal as identifier;
use brera_model::__internal as variable;

mod argument;
mod color;
mod commands;
mod compile_metadata;
mod compiler;
mod encoding;
mod expr;
mod form;
mod frontend;
mod hir;
mod hotkey;
mod lexer;
mod linker;
mod parser;
mod preprocessor;
mod pure_builtin;
use brera_regex as regex;
mod source;
mod symbol;
mod syntax;

#[cfg(test)]
mod model_contract_tests;

pub use brera_model::Value;
pub use brera_model::{
    AddInstruction, ArrayCopyInstruction, ArrayRemoveInstruction, ArrayShiftInstruction,
    ArraySortInstruction, AudioCommand, AudioInstruction, BackgroundImageCommand, BitOperation,
    BitUpdateInstruction, BundleVariable, CharacterOperation, CharacterTemplate,
    CharacterVarSetInstruction, CompileApproximation, CompileStats, ComputedVariable,
    DISPATCH_STAGE, DataTableColumnOptionsInstruction, DynamicCallInstruction, EastAsianLanguage,
    ErdIndexDictionary, ErdIndexEntry, ExtendedDataConfig, FaultInstruction, Function, FunctionId,
    FunctionParameter, GraphicsCommand, GraphicsInstruction, HtmlPrintInstruction,
    HtmlTagSplitInstruction, IndexName, IndexNameProvenance, InitialValue, Instruction,
    InstructionStore, JumpIfLoopEndInstruction, LinkedCharacterTemplate, LinkedIndexName,
    LinkedInitialVariable, LocalLabel, MixedExpression, PickupCharactersInstruction,
    PrintButtonInstruction, PrintDataInstruction, PrintImageInstruction, PrintShape, Program,
    ProgramBundle, ProgramSource, ProjectConfig, ReferenceSource, SaveCharaInstruction,
    SaveDataInstruction, SetInstruction, SetManyInstruction, SkippedFunction, SourceId,
    SourceRename, Span, SplitInstruction, StatusPrint, StringDataInstruction, SwapInstruction,
    SystemPhase, TextBoxCommand, TimedWaitInstruction, TimesInstruction, TooltipCommand,
    UpdateInstruction, ValueType, VarSetInstruction, VariableId, VariableLayout, VariableTarget,
    visit_instruction_function_calls,
};
pub use brera_model::{
    COMPATIBILITY_RULES, CompatibilityProfile, CompatibilityRuleSpec,
    DEFAULT_COMPATIBILITY_PROFILE, DEFAULT_COMPATIBILITY_PROFILE_ID,
    FEATURE_FAULT_DISPATCH_MISSING, FEATURE_FAULT_UNIMPLEMENTED, FEATURE_FAULT_UNKNOWN,
    FEATURE_FAULT_UNSUPPORTED, FeatureFaultSpec, compatibility_rule,
};
pub use brera_model::{
    CharacterTranslation, SourceTranslationContext, TranslationTable, TranslationTables,
};
pub use brera_model::{Diagnostic, Severity};
pub use brera_model::{
    DynamicMethodTraversal, FunctionCall, TemporaryKind, visit_function_calls_with,
};
pub use brera_model::{
    FunctionLayoutDescriptor, ParameterLayoutDescriptor, ProgramLayout, ProgramLayoutIssue,
    VariableLayoutDescriptor,
};
pub use brera_model::{
    PROJECT_CHARACTER_FIELDS, PROJECT_DATA_FORMATS, PROJECT_EXTENDED_DATA_KEYS,
    PROJECT_GAMEBASE_FIELDS, PROJECT_LOAD_PHASES, PROJECT_NAME_TABLES,
    PROJECT_VARIABLE_SIZE_RELATIONS, ProjectCharacterFieldKind, ProjectCharacterFieldSpec,
    ProjectDataFormatSpec, ProjectDataMatcher, ProjectExtendedDataKeySpec,
    ProjectExtendedDataResource, ProjectExtendedDataScope, ProjectGameBaseFieldKind,
    ProjectGameBaseFieldSpec, ProjectIndexTarget, ProjectLoadPhase, ProjectLoadPhaseSpec,
    ProjectNameTableSpec, ProjectVariableSizeRelationKind, ProjectVariableSizeRelationSpec,
    project_character_field, project_data_format, project_extended_data_key,
    project_gamebase_field, project_name_table, project_name_table_alias,
};
pub use brera_model::{
    PROJECT_CONFIG, PROJECT_CONFIG_LAYERS, ProjectConfigDefault, ProjectConfigKind,
    ProjectConfigLayerParser, ProjectConfigLayerSpec, ProjectConfigSpec, ProjectConfigValue,
    project_config_layer, project_config_spec,
};
pub use brera_model::{VARIABLES, VariableRegistrySpec, variable, variable_exact};
pub use brera_model::{
    has_invalid_expression_type, infer_expression_type, verify as verify_program,
};
pub use brera_string::EraString;
pub use color::color_from_name;
pub(crate) use commands::array_command::ArrayCommand;
pub(crate) use commands::assignment_command::AssignmentCommand;
pub(crate) use commands::console_control::{ConsoleControlCommand, DrawLineCommand};
pub(crate) use commands::console_style::ConsoleStyleCommand;
pub(crate) use commands::csv_command::CsvCommand;
pub(crate) use commands::data_table_command::DataTableCommand;
pub(crate) use commands::host_command::HostCommand;
pub(crate) use commands::media::MediaCommand;
pub(crate) use commands::output_command::OutputCommand;
pub(crate) use commands::random_command::RandomCommand;
pub(crate) use commands::reference_command::ReferenceCommand;
pub(crate) use commands::runtime_control::RuntimeControlCommand;
pub(crate) use commands::status_output::StatusOutputCommand;
pub(crate) use commands::text_command::TextCommand;
pub(crate) use commands::training::TrainingCommand;
pub use compile_metadata::{CompilePhase, CompileProgress};
pub use compiler::{
    CompileError, Compiler, compile_source_metadata, compile_source_paths, program_bundle_id,
};
pub(crate) use compiler::{comma_literal_argument, comma_literal_at};
pub use encoding::{Cp932Error, decode_cp932, encode_cp932, encoded_length, encoded_unit_length};
pub(crate) use expr::visit_variable_references;
#[doc(hidden)]
pub mod __internal {
    pub use crate::expr::dynamic_source;
    pub use brera_model::__internal::utf16_string_units;
    pub use brera_model::__internal::visit_variable_references;
}
pub use expr::{
    ArrayAggregate, ArrayAggregateExpr, ArrayCountExpr, ArrayFindExpr, ArrayMultiSortExExpr,
    ArrayPredicate, BinaryOp, BinaryRightFirstExpr, BuiltinColorMatrixExpr, BuiltinExpr,
    CharacterFindExpr, DataTableColumnNamesExpr, DataTableRowPairsExpr, DataTableRowRemoveExpr,
    DataTableRowWriteExpr, DataTableSelectExpr, DataTableToXmlExpr, DynamicMethodExpr,
    DynamicVarSetExpr, DynamicVariableExpr, DynamicVariableOperation, EnumerateFilesExpr,
    EnumerateNamesExpr, ExprBindingOptions, ExprCode, ExprCompiler, ExprOp, FormatExpr,
    FunctionExpr, GetNumExpr, IndexedExpr, MapGetKeysExpr, MutateExpr, NameMatch, NameRegistry,
    RegexMatchExpr, ReplaceExpr, ResolvedIndexNames, StringJoinExpr, TernaryExpr, UnaryOp,
    VariableLayouts, XmlAddExpr, XmlGetExpr, XmlRemoveExpr, XmlReplaceExpr, XmlSetExpr,
    visit_builtin_calls, visit_function_calls,
};
pub use form::FormCompiler;
pub use hotkey::{HotkeyExpression, HotkeyInstruction, HotkeyProgram};
pub use parser::{
    EventPriority, ParsedDeclaration, ParsedFile, ParsedFunction, ParsedLine, ParsedParameter,
    ParsedSizeDirective, Parser,
};
pub use preprocessor::{PreprocessorOutput, preprocess_sources, preprocess_sources_with_config};
pub use pure_builtin::{
    BuiltinError, evaluate as evaluate_pure_builtin, format_integer, format_integer_era,
    invariant_uppercase, to_full_width,
};
pub use regex::{
    CompiledRegex, DotnetCaptures, RegexMatch, ReplaceError, compile_regex_utf16,
    count_dotnet_utf16 as count_regex_utf16, decode_regex_text, encode_regex_text,
    has_unsupported_dotnet_regex, replace_dotnet as replace_regex_dotnet,
    replace_dotnet_utf16 as replace_regex_utf16,
};
pub use source::strip_comment;
pub use symbol::{Interner, NameMap};
pub use syntax::{
    DECLARATION_ATTRIBUTES, DECLARATION_LIMITS, DeclarationAttributeSpec, DeclarationLimitsSpec,
    DeclarationScope, MACRO_DIRECTIVES, MacroDirectiveSpec, OPERATORS, OperatorAssociativity,
    OperatorSpec, PREPROCESSOR_CONTROLS, PreprocessorArgument, PreprocessorControlKind,
    PreprocessorControlSpec, SYNTAX_DIRECTIVES, SyntaxDirectiveScope, SyntaxDirectiveSpec,
    declaration_attribute, macro_directive, operator, preprocessor_control, syntax_directive,
};

pub fn split_arguments(text: &str) -> Vec<&str> {
    argument::split(text)
}

pub fn compile_bundle(bundle: ProgramBundle) -> Result<Program, Vec<Diagnostic>> {
    CompileSession::new(bundle).run(|_| {})
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct CompileSourceDescriptor {
    pub path: String,
    pub layer: i32,
    pub bytes: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct SourceIdentity {
    pub(crate) bytes: u64,
    pub(crate) digest: [u8; 32],
}

pub const MAX_COMPILE_SOURCE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_COMPILE_FUNCTIONS: usize = 200_000;
pub const MAX_COMPILE_VARIABLES: usize = 1_000_000;
pub use brera_model::MAX_COMPILE_INSTRUCTIONS;

pub fn validate_compile_sources(
    sources: &[CompileSourceDescriptor],
) -> Result<(), Vec<Diagnostic>> {
    let total = sources
        .iter()
        .try_fold(0_u64, |total, source| total.checked_add(source.bytes))
        .ok_or_else(source_size_diagnostics)?;
    if total > MAX_COMPILE_SOURCE_BYTES {
        return Err(vec![Diagnostic::error(
            "E_SOURCE_SIZE",
            format!(
                "source byte total exceeds the supported {} MiB limit",
                MAX_COMPILE_SOURCE_BYTES / (1024 * 1024)
            ),
            Span::default(),
        )]);
    }
    Ok(())
}

fn source_size_diagnostics() -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "E_SOURCE_SIZE",
        "source byte total exceeds the supported range",
        Span::default(),
    )]
}

/// Supplies a stable source snapshot across the header and body passes.
/// `read_final` must return the same source bytes as the initial `read`; the
/// compiler validates the descriptor length and content before emitting code.
pub trait CompileSourceProvider {
    fn sources(&self) -> &[CompileSourceDescriptor];
    fn read(&mut self, index: usize) -> Result<String, String>;

    fn read_final(&mut self, index: usize) -> Result<String, String> {
        self.read(index)
    }

    /// Returns source bytes retained by the provider, excluding compiler-owned copies.
    fn retained_source_bytes(&self) -> u64 {
        0
    }
}

struct MemorySourceProvider {
    descriptors: Vec<CompileSourceDescriptor>,
    sources: Vec<Option<ProgramSource>>,
    retained_source_bytes: u64,
}

impl MemorySourceProvider {
    fn new(sources: Vec<ProgramSource>) -> Self {
        let descriptors = sources
            .iter()
            .map(|source| CompileSourceDescriptor {
                path: source.path.clone(),
                layer: source.layer,
                bytes: source.text.len() as u64,
            })
            .collect::<Vec<_>>();
        let retained_source_bytes = descriptors.iter().map(|source| source.bytes).sum();
        Self {
            descriptors,
            sources: sources.into_iter().map(Some).collect(),
            retained_source_bytes,
        }
    }
}

impl CompileSourceProvider for MemorySourceProvider {
    fn sources(&self) -> &[CompileSourceDescriptor] {
        &self.descriptors
    }

    fn read(&mut self, index: usize) -> Result<String, String> {
        self.sources
            .get(index)
            .and_then(Option::as_ref)
            .map(|source| source.text.clone())
            .ok_or_else(|| format!("source index {index} is out of range"))
    }

    fn read_final(&mut self, index: usize) -> Result<String, String> {
        let source = self
            .sources
            .get_mut(index)
            .and_then(Option::take)
            .ok_or_else(|| format!("source index {index} is out of range"))?;
        self.retained_source_bytes = self
            .retained_source_bytes
            .saturating_sub(source.text.len() as u64);
        Ok(source.text)
    }

    fn retained_source_bytes(&self) -> u64 {
        self.retained_source_bytes
    }
}

pub struct CompileSession {
    bundle: ProgramBundle,
    resumable: Option<compiler::ResumableCompileSession>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompileSourceRequest {
    pub index: usize,
    pub final_pass: bool,
}

impl CompileSession {
    pub fn new(bundle: ProgramBundle) -> Self {
        Self {
            bundle,
            resumable: None,
        }
    }

    pub fn new_with_source_descriptors(
        bundle: ProgramBundle,
        descriptors: Vec<CompileSourceDescriptor>,
    ) -> Result<Self, Vec<Diagnostic>> {
        if !bundle.sources.is_empty() {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_SUPPLY",
                "source-supplied compile bundle must not contain source text",
                Span::default(),
            )]);
        }
        validate_compile_sources(&descriptors)?;
        let compiler = Compiler::new(bundle.profile)
            .with_debug_mode(bundle.debug_mode)
            .with_gamebase_version_defined(bundle.gamebase_version_defined)
            .with_project_config(bundle.project_config.clone().unwrap_or_default())
            .with_initial_variables(bundle.initial_variables.clone())
            .with_character_templates(bundle.character_templates.clone())
            .with_index_names(bundle.index_names.clone())
            .with_extended_data(bundle.extended_data.clone())
            .with_translations(bundle.translations.clone())
            .with_renames(bundle.renames.clone());
        Ok(Self {
            bundle,
            resumable: Some(compiler::ResumableCompileSession::new(
                compiler,
                descriptors,
            )?),
        })
    }

    pub fn next_source_request(&mut self) -> Result<Option<CompileSourceRequest>, Vec<Diagnostic>> {
        self.resumable
            .as_mut()
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "compile session is not resumable",
                    Span::default(),
                )]
            })?
            .next_source()
    }

    pub fn drain_progress(&mut self) -> Vec<CompileProgress> {
        self.resumable
            .as_mut()
            .map_or_else(Vec::new, compiler::ResumableCompileSession::drain_progress)
    }

    pub fn source_order(&self) -> Option<Vec<u32>> {
        self.resumable
            .as_ref()
            .map(compiler::ResumableCompileSession::source_order)
    }

    pub fn supply_source(&mut self, index: usize, text: &str) -> Result<(), Vec<Diagnostic>> {
        self.resumable
            .as_mut()
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "compile session is not resumable",
                    Span::default(),
                )]
            })?
            .supply_source(index, text.to_owned())
    }

    pub fn supply_source_with_progress(
        &mut self,
        index: usize,
        text: &str,
        mut progress: impl FnMut(CompileProgress),
    ) -> Result<(), Vec<Diagnostic>> {
        self.resumable
            .as_mut()
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "compile session is not resumable",
                    Span::default(),
                )]
            })?
            .supply_source_with_progress(index, text.to_owned(), &mut progress)
    }

    pub fn run(
        self,
        mut progress: impl FnMut(CompileProgress),
    ) -> Result<Program, Vec<Diagnostic>> {
        if let Some(mut resumable) = self.resumable {
            let result = resumable.finish();
            for event in resumable.drain_progress() {
                progress(event);
            }
            return result;
        }
        let mut bundle = self.bundle;
        let provider = MemorySourceProvider::new(std::mem::take(&mut bundle.sources));
        Self::run_provider(bundle, provider, progress)
    }

    pub fn run_provider(
        bundle: ProgramBundle,
        provider: impl CompileSourceProvider,
        mut progress: impl FnMut(CompileProgress),
    ) -> Result<Program, Vec<Diagnostic>> {
        Compiler::new(bundle.profile)
            .with_debug_mode(bundle.debug_mode)
            .with_gamebase_version_defined(bundle.gamebase_version_defined)
            .with_project_config(bundle.project_config.unwrap_or_default())
            .with_initial_variables(bundle.initial_variables)
            .with_character_templates(bundle.character_templates)
            .with_index_names(bundle.index_names)
            .with_extended_data(bundle.extended_data)
            .with_translations(bundle.translations)
            .with_renames(bundle.renames)
            .compile_provider(provider, &mut progress)
    }
}

pub use brera_model::{
    BUILTINS, BuiltinConstantEvaluation, BuiltinFormSpec, BuiltinImplementation, BuiltinKind,
    BuiltinParameterMode, BuiltinParameterSpec, BuiltinProfile, BuiltinSignatureStatus,
    BuiltinSpec, BuiltinSuspension, BuiltinValueType, HostCapability, SpecialCapability, builtin,
    builtin_id,
};
