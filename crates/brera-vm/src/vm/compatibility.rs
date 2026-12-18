use brera_core::{
    BUILTINS, BuiltinConstantEvaluation, BuiltinFormSpec, BuiltinImplementation, BuiltinKind,
    BuiltinParameterMode, BuiltinParameterSpec, BuiltinSpec, BuiltinSuspension, BuiltinValueType,
    HostCapability, Program, SpecialCapability,
};
use serde::{
    Serialize, Serializer,
    ser::{SerializeSeq, SerializeStruct},
};
use sha2::{Digest, Sha256};
use std::io::{self, Write};

pub(crate) const CONTINUATION_COMPATIBILITY_VERSION: u32 = 1;
pub(crate) const VM_CONTINUATION_ABI: u32 = 1;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationCompatibility {
    pub version: u32,
    pub vm_abi: u32,
    pub digest: [u8; 32],
}

pub(crate) fn continuation_compatibility(program: &Program) -> ContinuationCompatibility {
    ContinuationCompatibility {
        version: CONTINUATION_COMPATIBILITY_VERSION,
        vm_abi: VM_CONTINUATION_ABI,
        digest: program_digest(program, program.variables.len()),
    }
}

struct HashWriter(Sha256);

impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgramFingerprint<'a> {
    translations: &'a brera_core::TranslationTables,
    profile: &'a brera_core::CompatibilityProfile,
    debug_mode: bool,
    gamebase_version_defined: bool,
    project_config: &'a brera_core::ProjectConfig,
    sources: &'a [String],
    hotkey: &'a Option<brera_core::HotkeyProgram>,
    macro_names: &'a [String],
    public_variable_names: &'a [String],
    functions: FunctionFingerprints<'a>,
    dispatch_chains: &'a [Vec<brera_core::FunctionId>],
    variables: &'a [String],
    variable_layouts: &'a [brera_core::VariableLayout],
    initial_variables: &'a [brera_core::LinkedInitialVariable],
    character_templates: CharacterTemplateFingerprints<'a>,
    index_names: &'a [brera_core::LinkedIndexName],
    index_name_provenance: &'a brera_core::IndexNameProvenance,
    extended_data: &'a brera_core::ExtendedDataConfig,
    strings: &'a [String],
    code: &'a brera_core::InstructionStore,
    entry: Option<brera_core::FunctionId>,
    builtin_usage: &'a [u32],
    builtin_sites: &'a [(u32, u32)],
    compile_approximations: &'a [brera_core::CompileApproximation],
    skipped_functions: &'a [brera_core::SkippedFunction],
    builtins: BuiltinRegistry,
}

struct CharacterTemplateFingerprints<'a>(&'a [brera_core::LinkedCharacterTemplate]);

impl Serialize for CharacterTemplateFingerprints<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut numbers = std::collections::HashSet::new();
        let mut csv_numbers = std::collections::HashSet::new();
        let unambiguous = self
            .0
            .iter()
            .all(|template| numbers.insert(template.no) && csv_numbers.insert(template.csv_no));
        let mut templates = self.0.iter().collect::<Vec<_>>();
        if unambiguous {
            templates
                .sort_unstable_by_key(|template| (template.no, template.special, template.csv_no));
        }
        let mut sequence = serializer.serialize_seq(Some(templates.len()))?;
        for template in templates {
            sequence.serialize_element(template)?;
        }
        sequence.end()
    }
}

struct FunctionFingerprints<'a>(&'a [brera_core::Function]);

impl Serialize for FunctionFingerprints<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for function in self.0 {
            sequence.serialize_element(&FunctionFingerprint(function))?;
        }
        sequence.end()
    }
}

struct FunctionFingerprint<'a>(&'a brera_core::Function);

impl Serialize for FunctionFingerprint<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let brera_core::Function {
            id,
            name,
            source_name,
            entry,
            end,
            source,
            span,
            parameters,
            local_variables,
            local_names,
            temporary_variables,
            labels,
            return_type,
            event,
            event_priority,
            event_later,
            event_single,
            callable,
        } = self.0;
        let mut state = serializer.serialize_struct(
            "Function",
            17 + usize::from(!temporary_variables.is_empty()),
        )?;
        state.serialize_field("id", id)?;
        state.serialize_field("name", name)?;
        state.serialize_field("sourceName", source_name)?;
        state.serialize_field("entry", entry)?;
        state.serialize_field("end", end)?;
        state.serialize_field("source", source)?;
        state.serialize_field("span", span)?;
        state.serialize_field("parameters", parameters)?;
        state.serialize_field("localVariables", local_variables)?;
        state.serialize_field("localNames", local_names)?;
        if !temporary_variables.is_empty() {
            state.serialize_field("temporaryVariables", temporary_variables)?;
        }
        state.serialize_field("labels", labels)?;
        state.serialize_field("returnType", return_type)?;
        state.serialize_field("event", event)?;
        state.serialize_field("eventPriority", event_priority)?;
        state.serialize_field("eventLater", event_later)?;
        state.serialize_field("eventSingle", event_single)?;
        state.serialize_field("callable", callable)?;
        state.end()
    }
}

struct BuiltinRegistry;

impl Serialize for BuiltinRegistry {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(BUILTINS.len()))?;
        for builtin in BUILTINS {
            sequence.serialize_element(&BuiltinFingerprint(builtin))?;
        }
        sequence.end()
    }
}

struct BuiltinFingerprint<'a>(&'a BuiltinSpec);

impl Serialize for BuiltinFingerprint<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let builtin = self.0;
        let mut state = serializer.serialize_struct("BuiltinFingerprint", 9)?;
        state.serialize_field("id", &builtin.id)?;
        state.serialize_field("name", builtin.name)?;
        state.serialize_field("kind", &builtin_kind(builtin.kind))?;
        state.serialize_field("capability", &host_capability(builtin.capability))?;
        state.serialize_field(
            "specialCapability",
            &builtin.special_capability.map(SpecialCapability::name),
        )?;
        state.serialize_field("suspension", &builtin_suspension(builtin.suspension))?;
        state.serialize_field(
            "constantEvaluation",
            &builtin_constant_evaluation(builtin.constant_evaluation),
        )?;
        state.serialize_field(
            "implementation",
            &builtin_implementation(builtin.implementation),
        )?;
        state.serialize_field("forms", &BuiltinForms(builtin.forms))?;
        state.end()
    }
}

struct BuiltinForms<'a>(&'a [BuiltinFormSpec]);

impl Serialize for BuiltinForms<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for form in self.0 {
            sequence.serialize_element(&BuiltinFormFingerprint(form))?;
        }
        sequence.end()
    }
}

struct BuiltinFormFingerprint<'a>(&'a BuiltinFormSpec);

impl Serialize for BuiltinFormFingerprint<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let form = self.0;
        let mut state = serializer.serialize_struct("BuiltinFormFingerprint", 7)?;
        state.serialize_field("name", form.name)?;
        state.serialize_field("kind", &builtin_kind(form.kind))?;
        state.serialize_field("parameters", &BuiltinParameters(form.parameters))?;
        state.serialize_field("returns", &builtin_value_type(form.returns))?;
        state.serialize_field("sameType", &form.same_type)?;
        state.serialize_field("minArity", &form.min_arity)?;
        state.serialize_field("maxArity", &form.max_arity)?;
        state.end()
    }
}

struct BuiltinParameters<'a>(&'a [BuiltinParameterSpec]);

impl Serialize for BuiltinParameters<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for parameter in self.0 {
            sequence.serialize_element(&BuiltinParameterFingerprint(parameter))?;
        }
        sequence.end()
    }
}

struct BuiltinParameterFingerprint<'a>(&'a BuiltinParameterSpec);

impl Serialize for BuiltinParameterFingerprint<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let parameter = self.0;
        let mut state = serializer.serialize_struct("BuiltinParameterFingerprint", 5)?;
        state.serialize_field("name", parameter.name)?;
        state.serialize_field("valueType", &builtin_value_type(parameter.value_type))?;
        state.serialize_field("mode", &builtin_parameter_mode(parameter.mode))?;
        state.serialize_field("optional", &parameter.optional)?;
        state.serialize_field("variadic", &parameter.variadic)?;
        state.end()
    }
}

fn program_digest(program: &Program, variable_count: usize) -> [u8; 32] {
    let Program {
        translations,
        program_id: _,
        profile,
        debug_mode,
        gamebase_version_defined,
        project_config,
        sources,
        source_layers: _,
        hotkey,
        source_order: _,
        macro_names,
        public_variable_names,
        functions,
        dispatch_chains,
        variables,
        variable_layouts,
        initial_variables,
        character_templates,
        index_names,
        index_name_provenance,
        extended_data,
        strings,
        code,
        entry,
        builtin_usage,
        builtin_sites,
        compile_approximations,
        skipped_functions,
        compile_stats: _,
        diagnostics: _,
    } = program;
    let fingerprint = ProgramFingerprint {
        translations,
        profile,
        debug_mode: *debug_mode,
        gamebase_version_defined: *gamebase_version_defined,
        project_config,
        sources,
        hotkey,
        macro_names,
        public_variable_names,
        functions: FunctionFingerprints(functions),
        dispatch_chains,
        variables: &variables[..variable_count],
        variable_layouts: &variable_layouts[..variable_count],
        initial_variables,
        character_templates: CharacterTemplateFingerprints(character_templates),
        index_names,
        index_name_provenance,
        extended_data,
        strings,
        code,
        entry: *entry,
        builtin_usage,
        builtin_sites,
        compile_approximations,
        skipped_functions,
        builtins: BuiltinRegistry,
    };
    let mut writer = HashWriter(Sha256::new());
    rmp_serde::encode::write_named(&mut writer, &fingerprint)
        .expect("program compatibility serialization");
    writer.0.finalize().into()
}

fn builtin_kind(kind: BuiltinKind) -> &'static str {
    match kind {
        BuiltinKind::Command => "command",
        BuiltinKind::Expression => "expression",
        BuiltinKind::Hybrid => "hybrid",
        BuiltinKind::Unknown => "unknown",
    }
}

fn host_capability(capability: HostCapability) -> &'static str {
    match capability {
        HostCapability::Vm => "vm",
        HostCapability::Input => "input",
        HostCapability::Filesystem => "filesystem",
        HostCapability::Console => "console",
        HostCapability::Graphics => "graphics",
        HostCapability::Audio => "audio",
        HostCapability::Time => "time",
        HostCapability::Network => "network",
        HostCapability::Async => "async",
    }
}

fn builtin_suspension(suspension: BuiltinSuspension) -> &'static str {
    match suspension {
        BuiltinSuspension::Never => "never",
        BuiltinSuspension::Input => "input",
        BuiltinSuspension::Host => "host",
        BuiltinSuspension::Yield => "yield",
    }
}

fn builtin_constant_evaluation(value: BuiltinConstantEvaluation) -> &'static str {
    match value {
        BuiltinConstantEvaluation::Never => "never",
        BuiltinConstantEvaluation::Arguments => "arguments",
        BuiltinConstantEvaluation::Context => "context",
    }
}

fn builtin_implementation(value: BuiltinImplementation) -> &'static str {
    match value {
        BuiltinImplementation::Supported => "supported",
        BuiltinImplementation::Partial => "partial",
        BuiltinImplementation::Unimplemented => "unimplemented",
        BuiltinImplementation::Unsupported => "unsupported",
    }
}

fn builtin_value_type(value: BuiltinValueType) -> &'static str {
    match value {
        BuiltinValueType::Integer => "integer",
        BuiltinValueType::String => "string",
        BuiltinValueType::Variable => "variable",
        BuiltinValueType::Function => "function",
        BuiltinValueType::Keyword => "keyword",
        BuiltinValueType::Any => "any",
        BuiltinValueType::None => "none",
    }
}

fn builtin_parameter_mode(value: BuiltinParameterMode) -> &'static str {
    match value {
        BuiltinParameterMode::Value => "value",
        BuiltinParameterMode::Reference => "reference",
        BuiltinParameterMode::Name => "name",
    }
}
