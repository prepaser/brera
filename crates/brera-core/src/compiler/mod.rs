use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    sync::Arc,
};

use thiserror::Error;

use crate::{
    CompatibilityProfile, Diagnostic, ExprCompiler, FormCompiler, Instruction, InstructionStore,
    Interner, NameMap, Program, ProgramSource, Span,
};

mod array_command;
pub(crate) mod artifact;
mod assignment;
mod character;
mod code_buffer;
mod compiler_phases;
mod console_control;
mod console_style;
mod control_flow;
mod csv;
mod data_block;
mod data_table;
mod declaration;
mod function;
mod function_call;
mod function_catch;
mod function_jump;
mod function_return;
mod graphics;
mod host_command;

mod initializer;
mod input;
mod media;
mod output_command;
mod print;
mod random;
mod reference;
mod runtime_control;
mod save;
mod status_output;
mod syntax;
mod system_phase;
mod text;
mod training;
mod try_list;
mod variable;

#[derive(Clone, Copy, Eq, PartialEq)]
enum IndexNameOrigin {
    Ignored,
    Primary,
    Erd,
}

fn index_name_origin(entry: &crate::IndexName, config: &crate::ProjectConfig) -> IndexNameOrigin {
    let format = crate::project_data_format(&entry.source);
    if format.is_some_and(|format| format.id == "erd-index") {
        return IndexNameOrigin::Erd;
    }
    let name = config.variable_name_key(&entry.variable);
    let builtin = (config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
        && crate::variable(&name).is_some();
    if !builtin {
        return if format.is_none() {
            IndexNameOrigin::Erd
        } else {
            IndexNameOrigin::Ignored
        };
    }
    let accepts =
        |table: &crate::ProjectNameTableSpec| {
            table.targets.iter().any(|target| {
                target.variable == name.as_str() && target.dimension == entry.dimension
            }) || (entry.dimension == 0
                && ((table.stem == "CDFLAG1" && name == "CDFLAGNAME1")
                    || (table.stem == "CDFLAG2" && name == "CDFLAGNAME2")))
        };
    let filename = entry
        .source
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&entry.source);
    let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    let supported = match crate::project_name_table(stem) {
        Some(table) => accepts(table),
        None if format.is_none() => crate::PROJECT_NAME_TABLES.iter().any(accepts),
        None => false,
    };
    if supported {
        IndexNameOrigin::Primary
    } else {
        IndexNameOrigin::Ignored
    }
}

use code_buffer::CodeBuffer;
pub(crate) use compiler_phases::ResumableCompileSession;
pub(crate) use print::{comma_literal_argument, comma_literal_at};

pub use artifact::program_bundle_id;
use artifact::{
    ProjectIdentity, config_initial_variables, program_id_from_fingerprints, semantic_mode,
};
use control_flow::scalar_target;
use syntax::mixed_argument;

#[cfg(test)]
const MAX_INITIAL_INSTRUCTION_CAPACITY: usize = 65_536;
const MAX_FUNCTION_LOCAL_SIZE: u32 = 1_000_000;

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("compilation failed")]
    Diagnostics,
}

fn binding_options(config: &crate::ProjectConfig) -> crate::ExprBindingOptions {
    let ignore_case = config.runtime_flag("IgnoreCase");
    crate::ExprBindingOptions {
        ignore_case,
        function_ignore_case: ignore_case && !config.runtime_flag("CompatiFunctionNoignoreCase"),
        allow_full_space: config.runtime_flag("SystemAllowFullSpace"),
        system_no_target: config.runtime_flag("SystemNoTarget"),
        compat_rand: config.runtime_flag("CompatiRAND"),
        translations_enabled: false,
        escaped_utf16: false,
        expand_triple_symbols: !config.runtime_flag("SystemIgnoreTripleSymbol"),
    }
}

pub struct Compiler {
    profile: CompatibilityProfile,
    debug_mode: bool,
    gamebase_version_defined: bool,
    variables: Interner,
    strings: Interner,
    declaration_layouts: NameMap<String, Box<crate::VariableLayout>>,
    global_declaration_names: HashSet<String>,
    aliases: NameMap<String, u32>,
    expression_functions: NameMap<String, u32>,
    initial_variables: Vec<crate::BundleVariable>,
    character_templates: Vec<crate::CharacterTemplate>,
    index_names: Vec<crate::IndexName>,
    extended_data: crate::ExtendedDataConfig,
    translations: crate::TranslationTables,
    translation_contexts: Vec<crate::SourceTranslationContext>,
    resolved_index_names: crate::ResolvedIndexNames,
    renames: Vec<crate::SourceRename>,
    source_macros: crate::preprocessor::MacroTable,
    expanded_source_bytes: u64,
    project_config: crate::ProjectConfig,
    binding_options: crate::ExprBindingOptions,
    hotkey_source: Option<ProgramSource>,
    builtin_usage: BTreeSet<u32>,
    builtin_sites: Vec<(u32, u32)>,
    compile_approximations: Vec<crate::CompileApproximation>,
    approximation_indices: HashMap<Span, smallvec::SmallVec<[usize; 1]>>,
    recoverable_branch_spans: HashMap<Span, RecoverableBranchKind>,
    deferred_line_errors: Vec<Diagnostic>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy)]
pub(super) enum RecoverableBranchKind {
    ElseIf,
    Case,
}

impl Compiler {
    pub fn new(profile: CompatibilityProfile) -> Self {
        let mut variables = Interner::default();
        variables.intern_upper("RESULT");
        variables.intern_upper("RESULTS");
        variables.intern_upper("ARG");
        variables.intern_upper("ARGS");
        variables.intern_upper("LOCAL");
        variables.intern_upper("LOCALS");
        for name in ["ASSI", "TARGET", "EJAC"] {
            variables.intern_upper(name);
        }
        for variable in crate::VARIABLES {
            if variable.computed != crate::ComputedVariable::None {
                variables.intern_upper(variable.name);
            }
        }
        let mut declaration_layouts = NameMap::default();
        declaration_layouts.insert(
            "ARG".into(),
            Box::new(crate::VariableLayout {
                dimensions: vec![100],
                ..crate::VariableLayout::default()
            }),
        );
        declaration_layouts.insert(
            "ARGS".into(),
            Box::new(crate::VariableLayout {
                value_type: crate::ValueType::String,
                dimensions: vec![100],
                ..crate::VariableLayout::default()
            }),
        );
        declaration_layouts.insert(
            "LOCAL".into(),
            Box::new(crate::VariableLayout {
                dimensions: vec![1_000],
                ..crate::VariableLayout::default()
            }),
        );
        declaration_layouts.insert(
            "LOCALS".into(),
            Box::new(crate::VariableLayout {
                value_type: crate::ValueType::String,
                dimensions: vec![100],
                ..crate::VariableLayout::default()
            }),
        );
        let project_config = crate::ProjectConfig::default();
        let binding_options = binding_options(&project_config);
        Self {
            profile,
            debug_mode: false,
            gamebase_version_defined: false,
            variables,
            strings: Interner::default(),
            declaration_layouts,
            global_declaration_names: HashSet::new(),
            aliases: NameMap::default(),
            expression_functions: NameMap::default(),
            initial_variables: Vec::new(),
            character_templates: Vec::new(),
            index_names: Vec::new(),
            extended_data: crate::ExtendedDataConfig::default(),
            translations: crate::TranslationTables::default(),
            translation_contexts: Vec::new(),
            resolved_index_names: NameMap::default(),
            renames: Vec::new(),
            source_macros: crate::preprocessor::MacroTable::empty(true),
            expanded_source_bytes: 0,
            project_config,
            binding_options,
            hotkey_source: None,
            builtin_usage: BTreeSet::new(),
            builtin_sites: Vec::new(),
            compile_approximations: Vec::new(),
            approximation_indices: HashMap::new(),
            recoverable_branch_spans: HashMap::new(),
            deferred_line_errors: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn account_expanded_source(&mut self, bytes: usize, span: Span) -> Result<(), Diagnostic> {
        self.expanded_source_bytes = self
            .expanded_source_bytes
            .checked_add(bytes as u64)
            .filter(|bytes| *bytes <= crate::MAX_COMPILE_SOURCE_BYTES)
            .ok_or_else(|| {
                Diagnostic::error("E_SOURCE_SIZE", "expanded source exceeds 512 MiB", span)
            })?;
        Ok(())
    }

    pub fn with_debug_mode(mut self, debug_mode: bool) -> Self {
        self.debug_mode = debug_mode;
        self
    }

    pub fn with_gamebase_version_defined(mut self, defined: bool) -> Self {
        self.gamebase_version_defined = defined;
        self
    }

    pub fn with_project_config(mut self, config: crate::ProjectConfig) -> Self {
        self.initial_variables
            .extend(config_initial_variables(&config));
        self.binding_options = binding_options(&config);
        self.project_config = config;
        self
    }

    pub fn with_initial_variables(mut self, variables: Vec<crate::BundleVariable>) -> Self {
        self.initial_variables.extend(variables);
        self
    }

    pub fn with_character_templates(mut self, templates: Vec<crate::CharacterTemplate>) -> Self {
        if !templates.is_empty() {
            for name in ["NO", "BASE", "MAXBASE", "STAIN", "RELATION", "CFLAG"] {
                self.variables.intern_upper(name);
            }
        }
        self.character_templates = templates;
        self
    }

    pub fn with_index_names(mut self, names: Vec<crate::IndexName>) -> Self {
        self.index_names = names;
        self
    }

    pub fn with_extended_data(mut self, config: crate::ExtendedDataConfig) -> Self {
        self.extended_data = config;
        self
    }

    pub fn with_translations(mut self, translations: crate::TranslationTables) -> Self {
        self.translations = translations;
        self
    }

    pub fn with_renames(mut self, renames: Vec<crate::SourceRename>) -> Self {
        self.renames = renames;
        self
    }

    pub fn with_hotkey_source(mut self, source: Option<ProgramSource>) -> Self {
        self.hotkey_source = source;
        self
    }

    pub fn compile(self, sources: Vec<ProgramSource>) -> Result<Program, Vec<Diagnostic>> {
        self.compile_with_progress(sources, &mut |_| {})
    }

    pub fn compile_with_progress(
        self,
        sources: Vec<ProgramSource>,
        progress: &mut dyn FnMut(crate::CompileProgress),
    ) -> Result<Program, Vec<Diagnostic>> {
        self.compile_provider(crate::MemorySourceProvider::new(sources), progress)
    }

    fn prepare_function_layout(
        &mut self,
        function_id: usize,
        function: &mut crate::hir::HirFunction,
        functions: &mut [crate::Function],
        skipped: &mut Vec<crate::SkippedFunction>,
    ) {
        let diagnostic_start = self.diagnostics.len();
        let mut aliases = NameMap::default();
        let mut local_variables = Vec::new();
        let mut local_names = Vec::new();
        for (name, value_type, directive, default_size) in [
            (
                "LOCAL",
                crate::ValueType::Integer,
                function.local_size.as_ref(),
                1_000,
            ),
            (
                "LOCALS",
                crate::ValueType::String,
                function.locals_size.as_ref(),
                100,
            ),
            ("ARG", crate::ValueType::Integer, None, 100),
            ("ARGS", crate::ValueType::String, None, 100),
        ] {
            let default_size = self
                .declaration_layouts
                .get(name)
                .and_then(|layout| layout.dimensions.first())
                .copied()
                .unwrap_or(default_size);
            let size = self.function_local_size(function, directive, default_size, name);
            let owner = self.project_config.function_name_key(&function.source_name);
            let symbol = format!("{name}@{owner}");
            let variable = self.variables.intern(symbol.clone());
            if !matches!(name, "ARG" | "ARGS") || !self.global_declaration_names.contains(name) {
                aliases.insert(name.to_owned(), variable);
            }
            local_variables.push(variable);
            local_names.push(name.to_owned());
            let size = if functions[function_id].event {
                self.declaration_layouts
                    .get(&symbol)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
                    .unwrap_or(default_size)
                    .max(size)
            } else if !functions[function_id].callable {
                self.declaration_layouts
                    .get(&symbol)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
                    .unwrap_or(size)
            } else {
                size
            };
            self.declaration_layouts.insert(
                symbol,
                Box::new(crate::VariableLayout {
                    value_type,
                    dimensions: vec![size],
                    ..crate::VariableLayout::default()
                }),
            );
        }
        let declaration_offset = local_variables.len();
        let mut local_names_seen = HashSet::new();
        for (index, declaration) in function.declarations.iter().enumerate() {
            let name = self.variable_name_key(&declaration.source_name);
            let duplicate = !local_names_seen.insert(name.clone());
            if duplicate {
                self.diagnostics.push(Diagnostic::error(
                    "E_LOCAL_DUPLICATE",
                    format!(
                        "local variable {} is declared more than once",
                        declaration.source_name
                    ),
                    declaration.span,
                ));
            }
            let suffix = if duplicate {
                format!("_DUP{index}")
            } else {
                String::new()
            };
            let symbol = format!("__BRERA_LOCAL_{function_id}_{name}{suffix}");
            let variable = self.variables.intern(symbol.clone());
            aliases.insert(name, variable);
            local_variables.push(variable);
            local_names.push(declaration.source_name.clone());
            self.declaration_layouts
                .insert(symbol, Box::new(Self::declaration_header(declaration)));
        }
        for (declaration, variable) in function
            .declarations
            .iter()
            .zip(&local_variables[declaration_offset..])
            .filter(|(declaration, _)| {
                declaration.constant
                    && declaration
                        .dimension_expressions
                        .iter()
                        .all(Option::is_none)
            })
        {
            let symbol = self
                .variables
                .get(*variable)
                .expect("local variable was interned")
                .to_owned();
            self.compile_declaration_initializers(&symbol, declaration, Some(&aliases), false);
        }
        let local_constants = function
            .declarations
            .iter()
            .zip(&local_variables[declaration_offset..])
            .filter(|(declaration, _)| {
                declaration.constant
                    && declaration
                        .dimension_expressions
                        .iter()
                        .all(Option::is_none)
                    && declaration.dimensions.iter().product::<u32>()
                        == declaration.initial_values.len() as u32
            })
            .filter_map(|(_, variable)| self.variables.get(*variable).map(str::to_owned))
            .collect::<Vec<_>>();
        self.fold_dimension_constants(&local_constants);
        for (declaration, variable) in function
            .declarations
            .iter()
            .zip(&local_variables[declaration_offset..])
            .filter(|(declaration, _)| {
                declaration.constant
                    && declaration
                        .dimension_expressions
                        .iter()
                        .any(Option::is_some)
            })
        {
            let symbol = self
                .variables
                .get(*variable)
                .expect("local variable was interned")
                .to_owned();
            let diagnostic_count = self.diagnostics.len();
            self.compile_declaration_initializers(&symbol, declaration, Some(&aliases), false);
            self.diagnostics.truncate(diagnostic_count);
        }
        let dimension_constants_names = function
            .declarations
            .iter()
            .zip(&local_variables[declaration_offset..])
            .filter(|(declaration, _)| declaration.constant)
            .filter_map(|(_, variable)| self.variables.get(*variable).map(str::to_owned))
            .collect::<Vec<_>>();
        let local_initializers = local_variables[declaration_offset..]
            .iter()
            .map(|variable| {
                self.variables
                    .get(*variable)
                    .and_then(|name| self.declaration_layouts.get(name))
                    .and_then(|layout| {
                        let mut has_varsize = false;
                        for code in &layout.initial_values {
                            crate::visit_builtin_calls(code, &mut |builtin| {
                                has_varsize |= builtin == crate::builtin_id::VARSIZE;
                            });
                        }
                        has_varsize.then(|| layout.initial_values.clone())
                    })
            })
            .collect::<Vec<_>>();
        let initial_dimension_constants =
            self.dimension_constant_values(&dimension_constants_names);
        let mut declaration_indices = HashMap::new();
        for (index, declaration) in function.declarations.iter().enumerate() {
            declaration_indices.insert(self.variable_name_key(&declaration.source_name), index);
        }
        let mut qualified_indices = HashMap::new();
        for (index, variable) in local_variables[declaration_offset..].iter().enumerate() {
            if let Some(name) = self.variables.get(*variable) {
                qualified_indices.insert(name.to_owned(), index);
            }
        }
        let mut dependents = vec![Vec::new(); function.declarations.len()];
        let mut indegree = vec![0_usize; function.declarations.len()];
        let constant_declarations = function
            .declarations
            .iter()
            .map(|declaration| declaration.constant)
            .collect::<Vec<_>>();
        for (index, declaration) in function.declarations.iter().enumerate() {
            let mut dependencies = if declaration.constant {
                self.variables
                    .get(local_variables[declaration_offset + index])
                    .map_or_else(HashSet::new, |symbol| {
                        self.constant_initializer_dependencies(symbol, &initial_dimension_constants)
                    })
            } else {
                HashSet::new()
            };
            for expression in declaration.dimension_expressions.iter().flatten() {
                let Ok(code) = self.compile_dimension_expression_inner(
                    expression,
                    Some(&aliases),
                    declaration.span,
                    false,
                ) else {
                    continue;
                };
                dependencies
                    .extend(self.dimension_dependency_names(&code, &initial_dimension_constants));
            }
            for dependency in dependencies {
                let dependency_index = qualified_indices
                    .get(&dependency)
                    .or_else(|| declaration_indices.get(&self.variable_name_key(&dependency)));
                if let Some(&dependency_index) = dependency_index
                    && Self::insert_dimension_dependency(&mut dependents, dependency_index, index)
                {
                    indegree[index] += 1;
                }
            }
        }
        let mut ready = VecDeque::from_iter(
            indegree
                .iter()
                .enumerate()
                .filter_map(|(index, &degree)| (degree == 0).then_some(index)),
        );
        let mut initial_order = Vec::with_capacity(function.declarations.len());
        while let Some(index) = ready.pop_front() {
            initial_order.push(index);
            for &dependent in &dependents[index] {
                indegree[dependent] -= 1;
                if indegree[dependent] == 0 {
                    ready.push_back(dependent);
                }
            }
        }
        if initial_order.len() != function.declarations.len() {
            let mut in_order = vec![false; function.declarations.len()];
            for &index in &initial_order {
                in_order[index] = true;
            }
            initial_order
                .extend((0..function.declarations.len()).filter(|index| !in_order[*index]));
        }
        let mut dimension_constants = Some(initial_dimension_constants);
        let mut pending = VecDeque::from_iter(initial_order);
        let mut queued = vec![true; function.declarations.len()];
        let mut last_changed = vec![false; function.declarations.len()];
        let evaluation_limit = function
            .declarations
            .len()
            .saturating_mul(4)
            .saturating_add(16);
        let mut evaluations = 0;
        while let Some(index) = pending.pop_front() {
            queued[index] = false;
            evaluations += 1;
            if let Some(original) = &local_initializers[index] {
                let mut initializers = original.clone();
                for code in &mut initializers {
                    self.rewrite_initializer_aliases(code, &aliases, true);
                }
                if let Some(name) = self
                    .variables
                    .get(local_variables[declaration_offset + index])
                    && let Some(layout) = self.declaration_layouts.get_mut(name)
                    && layout.initial_values != initializers
                {
                    layout.initial_values = initializers;
                    dimension_constants = None;
                }
            }
            let constants = dimension_constants
                .get_or_insert_with(|| self.dimension_constant_values(&dimension_constants_names));
            let mut dynamic_dependencies = self.compile_dimension_dependencies(
                &function.declarations[index],
                Some(&aliases),
                constants,
            );
            if let Some(initializers) = &local_initializers[index] {
                for code in initializers {
                    dynamic_dependencies.extend(self.dimension_dependency_names(code, constants));
                }
            } else if function.declarations[index].constant
                && let Some(symbol) = self
                    .variables
                    .get(local_variables[declaration_offset + index])
            {
                dynamic_dependencies
                    .extend(self.constant_initializer_dependencies(symbol, constants));
            }
            for dependency in dynamic_dependencies {
                let dependency_index = qualified_indices
                    .get(&dependency)
                    .or_else(|| declaration_indices.get(&self.variable_name_key(&dependency)));
                if let Some(&dependency_index) = dependency_index {
                    Self::insert_dimension_dependency(&mut dependents, dependency_index, index);
                }
            }
            let declaration = &mut function.declarations[index];
            let changed =
                self.resolve_declaration_dimensions(declaration, Some(&aliases), false, constants);
            last_changed[index] = changed;
            if changed {
                Self::queue_dimension_dependents(
                    index,
                    &dependents,
                    &constant_declarations,
                    &mut queued,
                    &mut pending,
                );
            }
            let variable = local_variables[declaration_offset + index];
            let symbol = self
                .variables
                .get(variable)
                .expect("local variable was interned")
                .to_owned();
            if let Some(layout) = self.declaration_layouts.get_mut(&symbol) {
                layout.dimensions.clone_from(&declaration.dimensions);
            }
            if changed
                && dependents[index]
                    .iter()
                    .any(|&dependent| constant_declarations[dependent])
            {
                dimension_constants = None;
            }
            if evaluations > evaluation_limit {
                break;
            }
        }
        if evaluations > evaluation_limit {
            let cyclic = Compiler::cyclic_dimension_nodes(&dependents);
            for (index, declaration) in function.declarations.iter().enumerate() {
                if cyclic[index] && last_changed[index] {
                    self.diagnostics.push(Diagnostic::error(
                        "E_DECLARATION_DIMENSION",
                        format!("{} dimension resolution did not converge", declaration.name),
                        declaration.span,
                    ));
                }
            }
        }
        for (index, (declaration, variable)) in function
            .declarations
            .iter_mut()
            .zip(&local_variables[declaration_offset..])
            .enumerate()
        {
            let symbol = self
                .variables
                .get(*variable)
                .expect("local variable was interned")
                .to_owned();
            let constants = dimension_constants
                .get_or_insert_with(|| self.dimension_constant_values(&dimension_constants_names));
            let changed =
                self.resolve_declaration_dimensions(declaration, Some(&aliases), true, constants);
            if let Some(layout) = self.declaration_layouts.get_mut(&symbol) {
                layout.dimensions.clone_from(&declaration.dimensions);
            }
            if changed
                && dependents[index]
                    .iter()
                    .any(|&dependent| constant_declarations[dependent])
            {
                dimension_constants = None;
            }
        }
        self.fold_local_constants(&local_constants);
        for (declaration, variable) in function
            .declarations
            .iter_mut()
            .zip(&local_variables[declaration_offset..])
        {
            let symbol = self
                .variables
                .get(*variable)
                .expect("local variable was interned")
                .to_owned();
            self.compile_declaration_initializers(&symbol, declaration, Some(&aliases), true);
        }
        let private_local_variables = &local_variables[declaration_offset..];
        let mut parameters = Vec::with_capacity(function.parameters.len());
        for parameter in &function.parameters {
            let binding = self.expr_binding_options();
            let start = self.variables.len();
            let result = ExprCompiler::compile_target_contextual_with_options(
                &parameter.target,
                &mut self.variables,
                &mut self.strings,
                Some(&aliases),
                Some(&self.expression_functions),
                Some(&self.resolved_index_names),
                0,
                Some(&self.declaration_layouts),
                binding,
                function.span,
            );
            self.register_qualified_local_layouts(start, Some(&aliases));
            let target = match result {
                Ok(target) => target,
                Err(error) => {
                    self.diagnostics.push(error);
                    continue;
                }
            };
            if let Some(name) = self.variables.get(target.variable)
                && name
                    .split_once('@')
                    .is_some_and(|(kind, _)| matches!(kind, "ARG" | "ARGS"))
                && let Some(index) = target.indices.first()
                && self.validate_declaration_initializer(index).is_ok()
                && let Ok(Some(declaration::DeclarationValue::Integer(index))) =
                    self.fold_declaration_initializer(index)
                && (0..i64::from(MAX_FUNCTION_LOCAL_SIZE)).contains(&index)
                && let Some(layout) = self.declaration_layouts.get_mut(name)
            {
                layout.dimensions[0] = layout.dimensions[0].max(index as u32 + 1);
            }
            let declaration_layouts = &self.declaration_layouts;
            let default_is_empty = parameter
                .default
                .as_deref()
                .is_some_and(|value| value.trim().is_empty());
            let default = if let Some(value) = parameter
                .default
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                let start = self.variables.len();
                let result = ExprCompiler::compile_named_with_options(
                    value,
                    &mut self.variables,
                    &mut self.strings,
                    Some(&aliases),
                    Some(&self.expression_functions),
                    Some(&self.resolved_index_names),
                    Some(declaration_layouts),
                    binding,
                    function.span,
                );
                self.register_qualified_local_layouts(start, Some(&aliases));
                match result {
                    Ok(value) => Some(value),
                    Err(error) => {
                        self.diagnostics.push(error);
                        None
                    }
                }
            } else {
                let layout = self
                    .variables
                    .get(target.variable)
                    .and_then(|name| declaration_layouts.get(name));
                let builtin_type = match self
                    .variables
                    .get(target.variable)
                    .map(|name| name.split_once('@').map_or(name, |(kind, _)| kind))
                {
                    Some("ARG") => Some(crate::ValueType::Integer),
                    Some("ARGS") => Some(crate::ValueType::String),
                    _ => None,
                };
                let implicit_type = if layout.is_some_and(|layout| layout.reference) {
                    None
                } else if default_is_empty {
                    if builtin_type.is_some() {
                        builtin_type
                    } else if private_local_variables.contains(&target.variable) {
                        layout.map(|layout| layout.value_type)
                    } else {
                        None
                    }
                } else if builtin_type.is_some() {
                    builtin_type
                } else if private_local_variables.contains(&target.variable) {
                    layout.map(|layout| layout.value_type)
                } else {
                    None
                };
                implicit_type.map(|value_type| match value_type {
                    crate::ValueType::Integer => smallvec::smallvec![crate::ExprOp::Int(0)],
                    crate::ValueType::String => {
                        smallvec::smallvec![crate::ExprOp::String(self.strings.intern(""))]
                    }
                })
            };
            parameters.push(crate::FunctionParameter { target, default });
        }
        functions[function_id].parameters = parameters.into();
        functions[function_id].local_variables = local_variables;
        functions[function_id].local_names = local_names;
        if self.isolate_function_errors(
            &function.name,
            &function.source_name,
            function.span,
            diagnostic_start,
            skipped,
        ) {
            functions[function_id].callable = false;
        }
    }

    pub(super) fn prepare_qualified_local_slots(&mut self, functions: &[crate::Function]) {
        for function in functions {
            let function_name = self.project_config.function_name_key(&function.source_name);
            for (name, value_type, size) in [
                ("LOCAL", crate::ValueType::Integer, 1_000),
                ("LOCALS", crate::ValueType::String, 100),
                ("ARG", crate::ValueType::Integer, 100),
                ("ARGS", crate::ValueType::String, 100),
            ] {
                let symbol = format!("{name}@{function_name}");
                self.variables.intern(symbol.clone());
                let size = self
                    .declaration_layouts
                    .get(name)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
                    .unwrap_or(size);
                self.declaration_layouts.entry(symbol).or_insert_with(|| {
                    Box::new(crate::VariableLayout {
                        value_type,
                        dimensions: vec![size],
                        ..crate::VariableLayout::default()
                    })
                });
            }
        }
    }

    fn register_qualified_local_layouts(
        &mut self,
        start: usize,
        aliases: Option<&NameMap<String, u32>>,
    ) {
        for index in start..self.variables.len() {
            let name = self.variables.get(index as u32).unwrap();
            if self.declaration_layouts.contains_key(name) {
                continue;
            }
            let Some(mut layout) = crate::variable::qualified_local_layout(name) else {
                continue;
            };
            let kind = name.split_once('@').unwrap().0;
            if let Some(size) = aliases
                .unwrap_or(&self.aliases)
                .get(kind)
                .and_then(|&id| self.variables.get(id))
                .and_then(|name| self.declaration_layouts.get(name))
                .and_then(|layout| layout.dimensions.first())
                .copied()
            {
                layout.dimensions[0] = size;
            }
            self.declaration_layouts
                .insert(name.to_owned(), Box::new(layout));
        }
    }

    fn isolate_function_errors(
        &mut self,
        name: &str,
        source_name: &str,
        span: Span,
        diagnostic_start: usize,
        skipped: &mut Vec<crate::SkippedFunction>,
    ) -> bool {
        let tail = self
            .diagnostics
            .drain(diagnostic_start..)
            .collect::<Vec<_>>();
        let (errors, warnings): (Vec<_>, Vec<_>) = tail
            .into_iter()
            .partition(|diagnostic| diagnostic.severity == crate::Severity::Error);
        self.diagnostics.extend(warnings);
        if errors.is_empty() {
            return false;
        }
        self.diagnostics
            .push(crate::frontend::skipped_warning(name, span, &errors));
        skipped.push(crate::SkippedFunction {
            name: name.into(),
            source_name: source_name.into(),
            span,
            diagnostics: errors,
        });
        true
    }

    fn function_local_size(
        &mut self,
        function: &crate::hir::HirFunction,
        directive: Option<&crate::hir::HirSizeDirective>,
        default_size: u32,
        name: &str,
    ) -> u32 {
        let Some(directive) = directive else {
            return default_size;
        };
        if crate::hir::is_event_label(&self.project_config.function_name_key(&function.source_name))
        {
            self.diagnostics.push(Diagnostic::warning(
                "W_DIRECTIVE_SIZE_EVENT",
                format!("#{name}SIZE is ignored on event functions"),
                directive.span,
            ));
            return default_size;
        }
        let binding = self.expr_binding_options();
        let declaration_layouts = &self.declaration_layouts;
        let code = match ExprCompiler::compile_named_with_options(
            &directive.expression,
            &mut self.variables,
            &mut self.strings,
            None,
            None,
            Some(&self.resolved_index_names),
            Some(declaration_layouts),
            binding,
            directive.span,
        ) {
            Ok(code) => code,
            Err(error) => {
                self.diagnostics.push(Diagnostic::warning(
                    "W_DIRECTIVE_SIZE",
                    format!("#{name}SIZE is ignored: {}", error.message),
                    directive.span,
                ));
                return default_size;
            }
        };
        let value = self
            .validate_declaration_initializer(&code)
            .map_err(str::to_owned)
            .and_then(|()| {
                self.fold_declaration_initializer(&code)
                    .and_then(|value| value.ok_or_else(|| "expression is not constant".to_owned()))
            });
        match value {
            Ok(crate::compiler::declaration::DeclarationValue::Integer(value))
                if (1..=i64::from(MAX_FUNCTION_LOCAL_SIZE)).contains(&value) =>
            {
                value as u32
            }
            Ok(crate::compiler::declaration::DeclarationValue::Integer(value)) => {
                self.diagnostics.push(Diagnostic::warning(
                    "W_DIRECTIVE_SIZE_RANGE",
                    format!("#{name}SIZE value {value} is outside 1..={MAX_FUNCTION_LOCAL_SIZE}"),
                    directive.span,
                ));
                default_size
            }
            Ok(crate::compiler::declaration::DeclarationValue::String(_)) => {
                self.diagnostics.push(Diagnostic::warning(
                    "W_DIRECTIVE_SIZE_TYPE",
                    format!("#{name}SIZE requires an integer expression"),
                    directive.span,
                ));
                default_size
            }
            Err(message) => {
                self.diagnostics.push(Diagnostic::warning(
                    "W_DIRECTIVE_SIZE",
                    format!("#{name}SIZE is ignored: {message}"),
                    directive.span,
                ));
                default_size
            }
        }
    }

    fn compile_command_fault(&mut self, command: &str, code: &mut CodeBuffer, span: Span) {
        let Some(builtin) = crate::builtin(command) else {
            if self.project_config.runtime_flag("CompatiErrorLine") {
                self.diagnostics.push(Diagnostic::warning(
                    "W_COMPAT_ERROR_LINE",
                    format!("unknown command {command} will fail when executed"),
                    span,
                ));
                code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                    code: crate::FEATURE_FAULT_UNKNOWN.code.into(),
                    message: crate::FEATURE_FAULT_UNKNOWN
                        .message
                        .replace("{name}", command),
                    checks: Vec::new(),
                    span,
                })));
                return;
            }
            self.diagnostics.push(Diagnostic::error(
                crate::FEATURE_FAULT_UNKNOWN.code,
                crate::FEATURE_FAULT_UNKNOWN
                    .message
                    .replace("{name}", command),
                span,
            ));
            return;
        };
        let fault = match builtin {
            spec if spec.implementation == crate::BuiltinImplementation::Unsupported => {
                crate::FEATURE_FAULT_UNSUPPORTED
            }
            spec if spec.implementation == crate::BuiltinImplementation::Unimplemented => {
                crate::FEATURE_FAULT_UNIMPLEMENTED
            }
            _ => crate::FEATURE_FAULT_DISPATCH_MISSING,
        };
        code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
            code: fault.code.into(),
            message: fault.message.replace("{name}", command),
            checks: Vec::new(),
            span,
        })));
    }

    fn recover_error_line(
        &mut self,
        diagnostic_start: usize,
        code: &mut CodeBuffer,
        body_start: usize,
        span: Span,
        allowed: &[&str],
    ) -> bool {
        if !self.project_config.runtime_flag("CompatiErrorLine") {
            return false;
        }
        let tail = &self.diagnostics[diagnostic_start..];
        let Some(error) = tail.iter().find(|diagnostic| {
            diagnostic.severity == crate::Severity::Error
                && allowed.contains(&diagnostic.code.as_str())
        }) else {
            return false;
        };
        if tail.iter().any(|diagnostic| {
            diagnostic.severity == crate::Severity::Error
                && !allowed.contains(&diagnostic.code.as_str())
        }) {
            return false;
        }
        let code_name = error.code.clone();
        let message = error.message.clone();
        let error_span = error.span;
        let warnings = tail
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::Severity::Warning)
            .cloned()
            .collect::<Vec<_>>();
        self.diagnostics.truncate(diagnostic_start);
        self.diagnostics.extend(warnings);
        code.truncate(body_start);
        self.diagnostics.push(Diagnostic::warning(
            "W_COMPAT_ERROR_LINE",
            format!("{message} will fail when executed"),
            error_span,
        ));
        code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
            code: code_name,
            message,
            checks: Vec::new(),
            span,
        })));
        true
    }

    fn compile_expression_command(
        &mut self,
        builtin: u32,
        argument: &str,
        code: &mut CodeBuffer,
        span: Span,
    ) -> bool {
        let Some(spec) = crate::BUILTINS.get(builtin as usize) else {
            return false;
        };
        if !matches!(
            spec.kind,
            crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
        ) {
            return false;
        }
        let expression = format!("{}({argument})", spec.name);
        let Some(value) = self.expr(&expression, span) else {
            return true;
        };
        let result = spec
            .forms
            .iter()
            .find(|form| {
                matches!(
                    form.kind,
                    crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                )
            })
            .map_or("RESULT", |form| {
                if form.returns == crate::BuiltinValueType::String {
                    "RESULTS"
                } else {
                    "RESULT"
                }
            });
        code.push(Instruction::Set(std::sync::Arc::new(
            crate::SetInstruction {
                target: control_flow::scalar_target(self.variables.intern(result)),
                value,
                span,
            },
        )));
        true
    }

    fn expr_binding_options(&self) -> crate::ExprBindingOptions {
        crate::ExprBindingOptions {
            translations_enabled: self.translations.has_name_tables(),
            ..self.binding_options
        }
    }

    fn variable_name_key(&self, name: &str) -> String {
        self.project_config.variable_name_key(name)
    }

    fn expr(&mut self, text: &str, span: Span) -> Option<crate::ExprCode> {
        let text = text.trim();
        if let Some(builtin) = trailing_data_table_pair_separator(text) {
            self.record_compile_approximation(
                builtin,
                "translator-trailing-expression-separator",
                span,
            );
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_TRAILING_EXPRESSION_SEPARATOR",
                "discarded a trailing DataTable pair separator",
                span,
            ));
        }
        let text = if let Some(normalized) = trailing_expression_separator(text) {
            self.record_compile_approximation(
                "EXPRESSION",
                "translator-trailing-expression-separator",
                span,
            );
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_TRAILING_EXPRESSION_SEPARATOR",
                "discarded a trailing expression separator",
                span,
            ));
            normalized
        } else {
            text
        };
        if text.starts_with("\\@") && text.ends_with("\\@") {
            return self.form(text, span);
        }
        let binding = self.expr_binding_options();
        let declaration_layouts = &self.declaration_layouts;
        let start = self.variables.len();
        let result = ExprCompiler::compile_named_with_options(
            text,
            &mut self.variables,
            &mut self.strings,
            Some(&self.aliases),
            Some(&self.expression_functions),
            Some(&self.resolved_index_names),
            Some(declaration_layouts),
            binding,
            span,
        );
        self.register_qualified_local_layouts(start, None);
        match result {
            Ok(value) => {
                self.warn_deprecated_builtins(&value, span);
                Some(value)
            }
            Err(mut error) => {
                let context = text.chars().take(160).collect::<String>();
                error.message = format!("{} while parsing {context}", error.message);
                self.diagnostics.push(error);
                None
            }
        }
    }

    fn record_compile_approximation(&mut self, builtin: &str, reason: &str, span: Span) {
        let indices = self.approximation_indices.entry(span).or_default();
        if let Some(index) = indices.iter().copied().find(|&index| {
            let event = &self.compile_approximations[index];
            event.builtin == builtin && event.reason == reason
        }) {
            let event = &mut self.compile_approximations[index];
            event.count = event.count.saturating_add(1);
        } else {
            indices.push(self.compile_approximations.len());
            self.compile_approximations
                .push(crate::CompileApproximation {
                    builtin: builtin.into(),
                    reason: reason.into(),
                    span,
                    count: 1,
                });
        }
    }

    fn target(&mut self, text: &str, span: Span) -> Option<crate::VariableTarget> {
        self.target_with_reference_mode(text, span, false)
    }

    fn array_reference_target(&mut self, text: &str, span: Span) -> Option<crate::VariableTarget> {
        self.target_with_reference_mode(text, span, true)
    }

    fn target_with_reference_mode(
        &mut self,
        text: &str,
        span: Span,
        array_reference: bool,
    ) -> Option<crate::VariableTarget> {
        let normalized = syntax::strip_outer_parentheses(text);
        if normalized != text.trim() {
            self.record_compile_approximation(
                "VARIABLE",
                "translator-parenthesized-variable-target",
                span,
            );
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_PARENTHESIZED_VARIABLE_TARGET",
                "discarded redundant parentheses around a variable target",
                span,
            ));
        }
        let binding = self.expr_binding_options();
        let declaration_layouts = &self.declaration_layouts;
        let start = self.variables.len();
        let result = if array_reference {
            ExprCompiler::compile_array_reference_target_contextual_with_options(
                normalized,
                &mut self.variables,
                &mut self.strings,
                Some(&self.aliases),
                Some(&self.expression_functions),
                Some(&self.resolved_index_names),
                0,
                Some(declaration_layouts),
                binding,
                span,
            )
        } else {
            ExprCompiler::compile_target_contextual_with_options(
                normalized,
                &mut self.variables,
                &mut self.strings,
                Some(&self.aliases),
                Some(&self.expression_functions),
                Some(&self.resolved_index_names),
                0,
                Some(declaration_layouts),
                binding,
                span,
            )
        };
        self.register_qualified_local_layouts(start, None);
        match result {
            Ok(target) => {
                for index in &target.indices {
                    self.warn_deprecated_builtins(index, span);
                }
                Some(target)
            }
            Err(error) => {
                self.diagnostics.push(error);
                None
            }
        }
    }

    fn savevar_variable(&mut self, text: &str, span: Span) -> Option<u32> {
        let target = self.target(text, span)?;
        let variable = target.variable;
        let name = self.variables.get(variable)?.to_owned();
        let Some(layout) = self
            .declaration_layouts
            .get(&name)
            .map(|layout| layout.as_ref().clone())
            .or_else(|| {
                (self.project_config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
                    .then(|| crate::variable(&name))
                    .flatten()
                    .map(crate::VariableLayout::from)
            })
        else {
            self.diagnostics.push(Diagnostic::error(
                "E_SAVEVAR_VARIABLE",
                format!("SAVEVAR variable {name} is not declared"),
                span,
            ));
            return None;
        };
        let (code, message) = if layout.constant {
            ("E_SAVEVAR_CONST", "SAVEVAR cannot save a constant variable")
        } else if layout.character {
            (
                "E_SAVEVAR_CHARACTER",
                "SAVEVAR cannot save a character variable; use SAVECHARA",
            )
        } else if crate::variable::qualified_local_layout(&name).is_some()
            || self.aliases.iter().any(|(name, alias)| {
                *alias == variable && matches!(name.as_str(), "ARG" | "ARGS" | "LOCAL" | "LOCALS")
            })
        {
            ("E_SAVEVAR_LOCAL", "SAVEVAR cannot save a local variable")
        } else if self.aliases.values().any(|alias| *alias == variable) {
            (
                "E_SAVEVAR_PRIVATE",
                "SAVEVAR cannot save a function-private variable",
            )
        } else if layout.computed != crate::ComputedVariable::None {
            (
                "E_SAVEVAR_COMPUTED",
                "SAVEVAR cannot save a computed variable",
            )
        } else if layout.reference {
            (
                "E_SAVEVAR_REFERENCE",
                "SAVEVAR cannot save a reference variable",
            )
        } else {
            return Some(variable);
        };
        self.diagnostics
            .push(Diagnostic::error(code, message, span));
        None
    }

    fn form(&mut self, text: &str, span: Span) -> Option<crate::ExprCode> {
        let binding = self.expr_binding_options();
        let declaration_layouts = &self.declaration_layouts;
        let start = self.variables.len();
        let result = FormCompiler::compile_named_with_form_options(
            text,
            &mut self.variables,
            &mut self.strings,
            Some(&self.aliases),
            Some(&self.expression_functions),
            Some(&self.resolved_index_names),
            Some(declaration_layouts),
            binding,
            !self.project_config.runtime_flag("SystemIgnoreTripleSymbol"),
            span,
        );
        self.register_qualified_local_layouts(start, None);
        match result {
            Ok(value) => {
                self.warn_deprecated_builtins(&value, span);
                Some(value)
            }
            Err(error) => {
                self.diagnostics.push(error);
                None
            }
        }
    }

    fn warn_deprecated_builtins(&mut self, code: &crate::ExprCode, span: Span) {
        let mut ids = Vec::new();
        crate::visit_builtin_calls(code, &mut |id| {
            if !ids.contains(&id) {
                ids.push(id);
            }
        });
        for id in ids {
            self.builtin_usage.insert(id);
            let Some(spec) = crate::BUILTINS.get(id as usize) else {
                continue;
            };
            let Some(replacement) = spec.replacement else {
                continue;
            };
            self.diagnostics.push(Diagnostic::warning(
                "W_BUILTIN_DEPRECATED",
                format!("{} is deprecated; use {replacement} instead", spec.name),
                span,
            ));
        }
    }

    fn record_builtin(&mut self, builtin: Option<u32>) {
        if let Some(builtin) = builtin {
            self.builtin_usage.insert(builtin);
        }
    }

    fn variable_id(&mut self, name: &str) -> u32 {
        let name = self.variable_name_key(name);
        self.aliases
            .get(&name)
            .copied()
            .unwrap_or_else(|| self.variables.intern(name))
    }

    fn resolve_index_names(&mut self) {
        for entry in &self.index_names {
            let variable_name = self.variable_name_key(&entry.variable);
            let layout = self
                .declaration_layouts
                .get(&variable_name)
                .map(|layout| layout.as_ref().clone())
                .or_else(|| {
                    (self.project_config.runtime_flag("IgnoreCase")
                        || variable_name == variable_name.to_uppercase())
                    .then(|| crate::variable(&variable_name))
                    .flatten()
                    .map(crate::VariableLayout::from)
                });
            let Some(layout) = layout else {
                continue;
            };
            let variable = self.variables.intern(variable_name.clone());
            let dimension = entry.dimension as usize;
            let Some(_size) = layout.dimensions.get(dimension).copied() else {
                self.diagnostics.push(Diagnostic::error(
                    "E_INDEX_NAME_DIMENSION",
                    format!(
                        "{} names dimension {} of {}, which has {} dimensions",
                        entry.source,
                        dimension + 1,
                        variable_name,
                        layout.dimensions.len()
                    ),
                    Span::default(),
                ));
                continue;
            };
            if entry.index < 0 {
                self.diagnostics.push(Diagnostic::error(
                    "E_INDEX_NAME_RANGE",
                    format!(
                        "{} maps {}:{} to negative index {}",
                        entry.source, variable_name, entry.name, entry.index
                    ),
                    Span::default(),
                ));
                continue;
            }
            let source_dimension = dimension + usize::from(layout.character);
            let index_name = entry.name.clone();
            let table = self
                .resolved_index_names
                .entry((variable, source_dimension))
                .or_default();
            table.entry(index_name).or_insert(entry.index);
        }
        self.resolve_character_template_names();
    }

    fn resolve_character_template_names(&mut self) {
        if self.character_templates.is_empty() {
            return;
        }
        let fields = ["NAME", "CALLNAME", "NICKNAME", "MASTERNAME"];
        let mut aliases = Vec::new();
        for template in &self.character_templates {
            for field in fields {
                let Some(value) = template.values.iter().rev().find(|value| {
                    value.indices.is_empty() && value.name.eq_ignore_ascii_case(field)
                }) else {
                    continue;
                };
                let Some(crate::InitialValue::String(text)) = value.value.as_ref() else {
                    continue;
                };
                if text.is_empty() {
                    continue;
                }
                aliases.push((text.as_str(), template.no));
            }
        }
        aliases.sort_by_key(|(_, no)| *no);
        let variable_name = self.variable_name_key("RELATION");
        let variable = self.variables.intern(variable_name.clone());
        let table = self.resolved_index_names.entry((variable, 1)).or_default();
        for (name, index) in aliases {
            if table.contains_key(name) {
                continue;
            }
            table.insert(name.to_owned(), index);
        }
    }
}

#[cfg(test)]
fn estimated_instruction_capacity(source_bytes: u64) -> usize {
    source_bytes
        .div_ceil(44)
        .try_into()
        .unwrap_or(usize::MAX)
        .min(MAX_INITIAL_INSTRUCTION_CAPACITY)
}

fn source_size_diagnostics() -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "E_SOURCE_SIZE",
        "source byte total exceeds the supported range",
        Span::default(),
    )]
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SourceDisposition {
    Compile,
    Hotkey,
    HotkeyAlias,
    ShadowedCompanion,
}

struct SourcePlan {
    sources: Vec<(usize, crate::CompileSourceDescriptor)>,
    hotkey: Option<(usize, crate::CompileSourceDescriptor)>,
}

pub fn compile_source_paths(
    descriptors: &[crate::CompileSourceDescriptor],
    use_lazy_loading: bool,
    sort_with_filename: bool,
) -> Vec<String> {
    let mut diagnostics = Vec::new();
    let plan = SourcePlan::from_descriptors(
        descriptors,
        use_lazy_loading,
        sort_with_filename,
        &mut diagnostics,
    );
    let mut paths = plan
        .sources
        .into_iter()
        .map(|(_, source)| source.path)
        .collect::<Vec<_>>();
    if let Some((_, source)) = plan.hotkey {
        paths.push(source.path);
    }
    paths
}

pub fn compile_source_metadata(
    descriptors: &[crate::CompileSourceDescriptor],
    use_lazy_loading: bool,
    sort_with_filename: bool,
) -> (Vec<u32>, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let plan = SourcePlan::from_descriptors(
        descriptors,
        use_lazy_loading,
        sort_with_filename,
        &mut diagnostics,
    );
    let order = plan
        .sources
        .iter()
        .chain(plan.hotkey.iter())
        .map(|(index, _)| *index as u32)
        .collect();
    (order, diagnostics)
}

#[derive(Clone)]
pub(crate) struct SourceMetadata {
    entries: Vec<SourceMetadataEntry>,
}

#[derive(Clone)]
struct SourceMetadataEntry {
    provider_index: usize,
    path: String,
    layer: i32,
}

impl SourceMetadata {
    pub(crate) fn from_descriptors(sources: &[(usize, crate::CompileSourceDescriptor)]) -> Self {
        Self {
            entries: sources
                .iter()
                .map(|(provider_index, source)| SourceMetadataEntry {
                    provider_index: *provider_index,
                    path: source.path.clone(),
                    layer: source.layer,
                })
                .collect(),
        }
    }

    pub(crate) fn push_source(&mut self, provider_index: usize, source: &crate::ProgramSource) {
        self.entries.push(SourceMetadataEntry {
            provider_index,
            path: source.path.clone(),
            layer: source.layer,
        });
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn into_program_parts(self) -> (Vec<String>, Vec<i32>, Vec<u32>) {
        self.entries
            .into_iter()
            .map(|entry| (entry.path, entry.layer, entry.provider_index as u32))
            .fold((Vec::new(), Vec::new(), Vec::new()), |mut parts, entry| {
                parts.0.push(entry.0);
                parts.1.push(entry.1);
                parts.2.push(entry.2);
                parts
            })
    }
}

impl SourcePlan {
    fn from_descriptors(
        descriptors: &[crate::CompileSourceDescriptor],
        use_lazy_loading: bool,
        sort_with_filename: bool,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Self {
        let mut sources = descriptors.iter().cloned().enumerate().collect::<Vec<_>>();
        sources.sort_by(|left, right| {
            left.1
                .layer
                .cmp(&right.1.layer)
                .then_with(|| {
                    crate::frontend::is_header_path(&right.1.path)
                        .cmp(&crate::frontend::is_header_path(&left.1.path))
                })
                .then_with(|| {
                    if sort_with_filename {
                        crate::frontend::compare_file_order_paths(&left.1.path, &right.1.path)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
        });
        let dispositions = source_dispositions(
            sources
                .iter()
                .map(|(_, source)| (source.layer, source.path.as_str())),
            use_lazy_loading,
        );
        let mut selected = Vec::with_capacity(sources.len());
        let mut hotkey = None;
        for (source, disposition) in sources.into_iter().zip(dispositions) {
            match disposition {
                SourceDisposition::Compile => selected.push(source),
                SourceDisposition::Hotkey => hotkey = Some(source),
                SourceDisposition::HotkeyAlias => {}
                SourceDisposition::ShadowedCompanion => diagnostics.push(Diagnostic::warning(
                    "W_SHADOWED_SOURCE_COMPANION",
                    format!("{} is shadowed by its earlier base source", source.1.path),
                    Span::default(),
                )),
            }
        }
        Self {
            sources: selected,
            hotkey,
        }
    }
}

pub(super) fn source_dispositions<'a>(
    sources: impl IntoIterator<Item = (i32, &'a str)>,
    use_lazy_loading: bool,
) -> Vec<SourceDisposition> {
    let sources = sources.into_iter().collect::<Vec<_>>();
    let paths = sources
        .iter()
        .copied()
        .map(|(layer, path)| (layer, path.to_ascii_lowercase()))
        .collect::<HashSet<_>>();
    let shadowed = if use_lazy_loading {
        paths
            .iter()
            .filter(|(layer, path)| {
                localized_source_base(path).is_some_and(|base| paths.contains(&(*layer, base)))
            })
            .cloned()
            .collect::<HashSet<_>>()
    } else {
        HashSet::new()
    };
    let selected_hotkey = sources
        .iter()
        .enumerate()
        .filter(|(_, (layer, path))| {
            path.eq_ignore_ascii_case("HOTKEY.ERB")
                && !shadowed.contains(&(*layer, path.to_ascii_lowercase()))
        })
        .min_by(|(_, (left_layer, left)), (_, (right_layer, right))| {
            left_layer.cmp(right_layer).then_with(|| left.cmp(right))
        })
        .map(|(index, (layer, _))| (index, *layer));
    sources
        .iter()
        .enumerate()
        .map(|(index, (layer, path))| {
            if shadowed.contains(&(*layer, path.to_ascii_lowercase())) {
                SourceDisposition::ShadowedCompanion
            } else if path.eq_ignore_ascii_case("HOTKEY.ERB") {
                if selected_hotkey == Some((index, *layer)) {
                    SourceDisposition::Hotkey
                } else if selected_hotkey
                    .is_some_and(|(_, selected_layer)| selected_layer == *layer)
                {
                    SourceDisposition::HotkeyAlias
                } else {
                    SourceDisposition::Compile
                }
            } else {
                SourceDisposition::Compile
            }
        })
        .collect()
}

fn localized_source_base(path: &str) -> Option<String> {
    path.to_ascii_lowercase()
        .strip_suffix("_t.erb")
        .map(|stem| format!("{stem}.erb"))
}

pub(super) fn trailing_expression_separator(text: &str) -> Option<&str> {
    let value = text.strip_suffix(',')?.trim_end();
    (!value.is_empty() && !value.ends_with(',')).then_some(value)
}

fn trailing_data_table_pair_separator(text: &str) -> Option<&'static str> {
    let text = text.trim();
    let close = text.strip_suffix(')')?.trim_end();
    if !close.ends_with(',') {
        return None;
    }
    let open = close.find('(')?;
    let name = close[..open].trim();
    let (builtin, base) = if name.eq_ignore_ascii_case("DT_ROW_ADD") {
        ("DT_ROW_ADD", 1)
    } else if name.eq_ignore_ascii_case("DT_ROW_SET") {
        ("DT_ROW_SET", 2)
    } else {
        return None;
    };
    let arguments = crate::split_arguments(&close[open + 1..]);
    (arguments.len() >= base && !(arguments.len() - base).is_multiple_of(2)).then_some(builtin)
}

fn callable_dispatch_chains(
    chains: Vec<Vec<crate::FunctionId>>,
    functions: &mut [crate::Function],
    project_config: &crate::ProjectConfig,
) -> (Vec<Vec<crate::FunctionId>>, Vec<Option<crate::FunctionId>>) {
    let mut output = vec![Vec::new(); functions.len()];
    let mut redirects = vec![None; functions.len()];
    for (static_representative, chain) in chains.into_iter().enumerate() {
        if chain.is_empty() {
            continue;
        }
        let mut callable_chain = Vec::with_capacity(chain.len());
        for function in chain {
            if function == crate::DISPATCH_STAGE {
                if !callable_chain.is_empty()
                    && callable_chain.last() != Some(&crate::DISPATCH_STAGE)
                {
                    callable_chain.push(function);
                }
            } else if functions
                .get(function as usize)
                .is_some_and(|function| function.callable)
            {
                callable_chain.push(function);
            }
        }
        if callable_chain.last() == Some(&crate::DISPATCH_STAGE) {
            callable_chain.pop();
        }
        let Some(first) = callable_chain
            .iter()
            .copied()
            .find(|function| *function != crate::DISPATCH_STAGE)
        else {
            let Some(representative) = functions
                .get(static_representative)
                .filter(|function| function.event)
            else {
                continue;
            };
            let name = project_config.function_name_key(if representative.source_name.is_empty() {
                &representative.name
            } else {
                &representative.source_name
            });
            for function in functions.iter_mut().filter(|function| {
                function.event
                    && project_config.function_name_key(if function.source_name.is_empty() {
                        &function.name
                    } else {
                        &function.source_name
                    }) == name
            }) {
                function.callable = false;
            }
            continue;
        };
        let representative = functions
            .get(static_representative)
            .filter(|function| function.callable)
            .map_or(first, |function| function.id);
        output[representative as usize] = callable_chain;
        redirects[static_representative] = Some(representative);
    }
    (output, redirects)
}

fn redirect_event_targets(code: &mut InstructionStore, redirects: &[Option<crate::FunctionId>]) {
    for instruction in code.iter_mut() {
        let function = match instruction {
            Instruction::Begin { function, .. } | Instruction::CallEvent { function, .. } => {
                function
            }
            _ => continue,
        };
        if let Some(Some(target)) = redirects.get(*function as usize) {
            *function = *target;
        }
    }
}

fn isolate_verifier_errors(
    program: &mut Program,
    diagnostics: Vec<Diagnostic>,
    recoverable_branch_spans: &HashMap<Span, RecoverableBranchKind>,
) -> Vec<Diagnostic> {
    if diagnostics.is_empty() {
        return Vec::new();
    }
    let mut owners = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.span, None))
        .collect::<HashMap<_, _>>();
    let mut unresolved = owners.len();
    let mut resolve = |span, index| {
        if let Some(owner) = owners.get_mut(&span)
            && owner.is_none()
        {
            *owner = Some(index);
            unresolved -= 1;
        }
        unresolved == 0
    };
    'functions: for (index, function) in program.functions.iter().enumerate() {
        if !function.callable {
            continue;
        }
        if resolve(function.span, index) {
            break;
        }
        for variable in &function.local_variables {
            if let Some(layout) = program.variable_layouts.get(*variable as usize)
                && !layout.initial_values.is_empty()
                && resolve(layout.initializer_span, index)
            {
                break 'functions;
            }
        }
        for instruction in program
            .code
            .iter_range(function.entry as usize..function.end as usize)
        {
            if resolve(instruction.span(), index) {
                break 'functions;
            }
        }
    }
    let recover_lines = program.project_config.runtime_flag("CompatiErrorLine");
    let mut recovered = HashMap::new();
    if recover_lines {
        let mut span_allowed = HashMap::new();
        for diagnostic in &diagnostics {
            let allowed = matches!(
                diagnostic.code.as_str(),
                "E_VERIFY_BINARY_TYPE"
                    | "E_FULLWIDTH_SPACE"
                    | "E_BUILTIN_TYPE"
                    | "E_PRINT_TYPE"
                    | "E_VERIFY_ASSIGN_TYPE"
                    | "E_VERIFY_CONDITION_TYPE"
                    | "E_VERIFY_INTEGER_OPERAND_TYPE"
                    | "E_VERIFY_TERNARY_TYPE"
            ) || (diagnostic.code == "E_CASE_TYPE"
                && matches!(
                    recoverable_branch_spans.get(&diagnostic.span),
                    Some(RecoverableBranchKind::Case)
                ));
            span_allowed
                .entry(diagnostic.span)
                .and_modify(|current| *current &= allowed)
                .or_insert(allowed);
        }
        let mut protected = program
            .functions
            .iter()
            .map(|function| function.span)
            .collect::<HashSet<_>>();
        protected.extend(program.variable_layouts.iter().filter_map(|layout| {
            (!layout.initial_values.is_empty()).then_some(layout.initializer_span)
        }));
        let candidates = span_allowed
            .iter()
            .filter_map(|(span, allowed)| (*allowed && !protected.contains(span)).then_some(*span))
            .collect::<HashSet<_>>();
        let mut diagnostics_by_span = HashMap::new();
        for diagnostic in &diagnostics {
            if candidates.contains(&diagnostic.span) {
                diagnostics_by_span
                    .entry(diagnostic.span)
                    .or_insert_with(|| diagnostic.clone());
            }
        }
        for instruction in program.code.iter() {
            let span = instruction.span();
            if candidates.contains(&span)
                && !matches!(instruction, Instruction::TrackBuiltin { .. })
                && let Some(diagnostic) = diagnostics_by_span.get(&span)
            {
                recovered.insert(span, diagnostic.clone());
            }
        }
        if !recovered.is_empty() {
            for (index, instruction) in program.code.iter_mut().enumerate() {
                if matches!(instruction, Instruction::TrackBuiltin { .. }) {
                    continue;
                }
                let Some(diagnostic) = recovered.get(&instruction.span()).cloned() else {
                    continue;
                };
                match (
                    recoverable_branch_spans.get(&instruction.span()),
                    &*instruction,
                ) {
                    (Some(_), Instruction::JumpIfFalse { target, span, .. }) => {
                        *instruction = Instruction::Jump {
                            target: *target,
                            span: *span,
                        };
                        continue;
                    }
                    (Some(RecoverableBranchKind::Case), Instruction::ValidateCase { span, .. }) => {
                        *instruction = Instruction::Jump {
                            target: index as u32 + 1,
                            span: *span,
                        };
                        continue;
                    }
                    _ => {}
                }
                *instruction = crate::Instruction::Fault(Box::new(crate::FaultInstruction {
                    code: diagnostic.code,
                    message: diagnostic.message,
                    checks: Vec::new(),
                    span: diagnostic.span,
                }));
            }
        }
    }
    let mut function_errors = vec![Vec::new(); program.functions.len()];
    let mut fatal = Vec::new();
    let mut warned = HashSet::new();
    for diagnostic in diagnostics {
        if let Some(recovered) = recovered.get(&diagnostic.span) {
            if warned.insert(diagnostic.span) {
                program.diagnostics.push(crate::Diagnostic::warning(
                    "W_COMPAT_ERROR_LINE",
                    format!("{} will fail when executed", recovered.message),
                    diagnostic.span,
                ));
            }
            continue;
        }
        if let Some(Some(owner)) = owners.get(&diagnostic.span) {
            function_errors[*owner].push(diagnostic);
        } else {
            fatal.push(diagnostic);
        }
    }
    if function_errors.iter().all(Vec::is_empty) && recovered.is_empty() {
        return fatal;
    }
    for (function, errors) in program.functions.iter_mut().zip(function_errors) {
        if errors.is_empty() {
            continue;
        }
        function.callable = false;
        function.labels.clear();
        program.diagnostics.push(crate::frontend::skipped_warning(
            &function.name,
            function.span,
            &errors,
        ));
        program.skipped_functions.push(crate::SkippedFunction {
            name: function.name.clone(),
            source_name: function.source_name.clone(),
            span: function.span,
            diagnostics: errors,
        });
    }
    let (chains, redirects) = callable_dispatch_chains(
        std::mem::take(&mut program.dispatch_chains),
        &mut program.functions,
        &program.project_config,
    );
    program.dispatch_chains = chains;
    redirect_event_targets(&mut program.code, &redirects);
    program.entry = program
        .entry
        .filter(|function| program.functions[*function as usize].callable);
    program.compile_stats.callable_functions = program
        .functions
        .iter()
        .filter(|function| function.callable)
        .count() as u32;
    program.compile_stats.skipped_functions = program.skipped_functions.len() as u32;
    fatal.extend(crate::verify_program(program));
    fatal
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "diagnostic_tests.rs"]
mod diagnostic_tests;

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod dispatch_tests;
