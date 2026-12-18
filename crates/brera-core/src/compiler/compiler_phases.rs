use super::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};

struct LinkPhase {
    preprocessor: crate::preprocessor::PreprocessorSession,
    source_identities: Vec<crate::SourceIdentity>,
    program_id: u64,
    source_metadata: crate::compiler::SourceMetadata,
    source_bytes: u64,
    macro_names: Vec<String>,
    skipped_functions: Vec<crate::SkippedFunction>,
    public_variable_names: Vec<String>,
    functions: Vec<crate::Function>,
    function_ids: FunctionIdIndex,
    resolved_names: crate::NameMap<String, crate::FunctionId>,
    return_types: Vec<Option<crate::ValueType>>,
    dispatch_chains: Vec<Vec<crate::FunctionId>>,
}
struct AssemblyInput {
    program_id: u64,
    source_metadata: crate::compiler::SourceMetadata,
    hotkey: Option<crate::HotkeyProgram>,
    hotkey_source_index: Option<usize>,
    macro_names: Vec<String>,
    public_variable_names: Vec<String>,
    functions: Vec<crate::Function>,
    dispatch_chains: Vec<Vec<crate::FunctionId>>,
    code: crate::InstructionStore,
    skipped_functions: Vec<crate::SkippedFunction>,
    source_bytes: u64,
    resolved_names: crate::NameMap<String, crate::FunctionId>,
}

fn instruction_limit_diagnostics(span: Span) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "E_COMPILE_LIMIT",
        format!(
            "instruction count exceeds the supported {} limit",
            crate::MAX_COMPILE_INSTRUCTIONS
        ),
        span,
    )]
}

pub(crate) struct ResumableCompileSession {
    compiler: Compiler,
    sources: Vec<(usize, crate::CompileSourceDescriptor)>,
    hotkey: Option<(usize, crate::CompileSourceDescriptor)>,
    frontend: Option<crate::frontend::FrontendSession>,
    body: Option<ResumableBody>,
    pending_hotkey: bool,
    result: Option<Result<crate::Program, Vec<Diagnostic>>>,
    progress: Vec<crate::CompileProgress>,
}

struct ResumableBody {
    translations_enabled: bool,
    preprocessor: crate::preprocessor::PreprocessorSession,
    header_warning_diagnostics: HashSet<crate::Diagnostic>,
    source_identities: Vec<crate::SourceIdentity>,
    sources: Vec<(usize, crate::CompileSourceDescriptor)>,
    source_cursor: usize,
    remaining_source_bytes: u64,
    function_ids: FunctionIdIndex,
    resolved_names: crate::NameMap<String, crate::FunctionId>,
    return_types: Vec<Option<crate::ValueType>>,
    functions: Vec<crate::Function>,
    skipped_functions: Vec<crate::SkippedFunction>,
    skipped_ids: HashSet<(Span, String)>,
    indexed_skipped: usize,
    code: super::CodeBuffer,
    source_bytes: u64,
    program_id: u64,
    source_metadata: crate::compiler::SourceMetadata,
    macro_names: Vec<String>,
    public_variable_names: Vec<String>,
    dispatch_chains: Vec<Vec<crate::FunctionId>>,
}

type FunctionSpan = (u32, u32, u32);

struct FunctionIdIndex {
    by_span: std::collections::HashMap<FunctionSpan, usize>,
    by_full_span: Option<std::collections::HashMap<FunctionSpan, Vec<(String, usize)>>>,
}

impl FunctionIdIndex {
    fn new(functions: &[crate::Function]) -> Self {
        let mut by_span = std::collections::HashMap::with_capacity(functions.len());
        let mut has_collision = false;
        for (index, function) in functions.iter().enumerate() {
            if by_span
                .insert(
                    (function.source, function.span.line, function.span.column),
                    index,
                )
                .is_some()
            {
                has_collision = true;
            }
        }
        let by_full_span = has_collision.then(|| {
            let mut by_full_span = std::collections::HashMap::new();
            for (index, function) in functions.iter().enumerate() {
                by_full_span
                    .entry((function.source, function.span.line, function.span.column))
                    .or_insert_with(Vec::new)
                    .push((function.source_name.clone(), index));
            }
            by_full_span
        });
        Self {
            by_span,
            by_full_span,
        }
    }

    fn get(
        &self,
        functions: &[crate::Function],
        source: u32,
        line: u32,
        column: u32,
        name: &str,
    ) -> Option<usize> {
        let span = (source, line, column);
        let index = if let Some(by_full_span) = &self.by_full_span {
            by_full_span
                .get(&span)
                .and_then(|functions| {
                    functions
                        .iter()
                        .rev()
                        .find(|(candidate, _)| candidate == name)
                })
                .map(|(_, index)| *index)
        } else {
            self.by_span.get(&span).copied()
        }?;
        functions
            .get(index)
            .filter(|function| {
                if function.source_name.is_empty() {
                    function.name == name
                } else {
                    function.source_name == name
                }
            })
            .map(|_| index)
    }
}

impl ResumableCompileSession {
    pub(crate) fn source_order(&self) -> Vec<u32> {
        self.sources
            .iter()
            .map(|(index, _)| *index as u32)
            .chain(self.hotkey.iter().map(|(index, _)| *index as u32))
            .collect()
    }

    pub(crate) fn new(
        compiler: Compiler,
        mut descriptors: Vec<crate::CompileSourceDescriptor>,
    ) -> Result<Self, Vec<Diagnostic>> {
        let use_lazy_loading = compiler.project_config.use_lazy_loading;
        let sort_with_filename = compiler.project_config.runtime_flag("SortWithFilename");
        let mut diagnostics = Vec::new();
        let mut plan = SourcePlan::from_descriptors(
            &descriptors,
            use_lazy_loading,
            sort_with_filename,
            &mut diagnostics,
        );
        if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::Severity::Error)
        {
            return Err(diagnostics);
        }
        let mut compiler = compiler;
        let provider_hotkey = plan.hotkey.is_some();
        if let Some(source) = compiler.hotkey_source.as_ref() {
            let hotkey_index = plan
                .hotkey
                .as_ref()
                .map_or(descriptors.len(), |(index, _)| *index);
            if provider_hotkey {
                let provider_source = plan.hotkey.as_ref().expect("provider hotkey");
                diagnostics.push(Diagnostic::warning(
                    "W_HOTKEY_SOURCE_OVERRIDE",
                    format!(
                        "{} overrides provider hotkey source {}",
                        source.path, provider_source.1.path
                    ),
                    Span::default(),
                ));
            }
            let descriptor = crate::CompileSourceDescriptor {
                path: source.path.clone(),
                layer: source.layer,
                bytes: source.text.len() as u64,
            };
            if provider_hotkey {
                descriptors[hotkey_index] = descriptor.clone();
            } else {
                descriptors.push(descriptor.clone());
            }
            crate::validate_compile_sources(&descriptors)?;
            plan.hotkey = Some((hotkey_index, descriptor));
        }
        let pending_hotkey = provider_hotkey && compiler.hotkey_source.is_none();
        compiler.diagnostics.extend(diagnostics);
        let frontend = crate::frontend::FrontendSession::new(
            &plan.sources,
            &compiler.renames,
            compiler.debug_mode,
            compiler.project_config.runtime_flag("IgnoreCase"),
            compiler.project_config.runtime_flag("SystemAllowFullSpace"),
            compiler.project_config.runtime_flag("CompatiErrorLine"),
            crate::preprocessor::configured_continuation_separator(&compiler.project_config),
            compiler.translations.has_name_tables(),
        );
        let source_total = plan.sources.len() as u32;
        Ok(Self {
            compiler,
            sources: plan.sources,
            hotkey: plan.hotkey,
            frontend: Some(frontend),
            body: None,
            pending_hotkey,
            result: None,
            progress: vec![
                crate::CompileProgress {
                    phase: crate::CompilePhase::Discovery,
                    completed: source_total,
                    total: source_total,
                    retained_source_bytes: descriptors.iter().map(|source| source.bytes).sum(),
                    instruction_count: 0,
                },
                crate::CompileProgress {
                    phase: crate::CompilePhase::Headers,
                    completed: 0,
                    total: source_total,
                    retained_source_bytes: descriptors.iter().map(|source| source.bytes).sum(),
                    instruction_count: 0,
                },
            ],
        })
    }

    pub(crate) fn drain_progress(&mut self) -> Vec<crate::CompileProgress> {
        std::mem::take(&mut self.progress)
    }

    pub(crate) fn next_source(
        &mut self,
    ) -> Result<Option<crate::CompileSourceRequest>, Vec<Diagnostic>> {
        if self.result.is_some() {
            return Ok(None);
        }
        if self.pending_hotkey {
            let (index, _descriptor) = self.hotkey.as_ref().expect("hotkey request");
            return Ok(Some(crate::CompileSourceRequest {
                index: *index,
                final_pass: true,
            }));
        }
        if let Some(frontend) = self.frontend.as_mut() {
            if let Some(index) = frontend.next_source() {
                return Ok(Some(crate::CompileSourceRequest {
                    index: self.sources[index].0,
                    final_pass: false,
                }));
            }
            let frontend = self.frontend.take().expect("frontend session").finish()?;
            let link = self.compiler.link_phase(frontend)?;
            let header_warning_diagnostics = self
                .compiler
                .diagnostics
                .iter()
                .filter(|diagnostic| {
                    matches!(
                        diagnostic.code.as_str(),
                        "W_FUNCTION_SKIPPED" | "W_DIRECTIVE_SIZE" | "W_DIRECTIVE_SIZE_DUPLICATE"
                    )
                })
                .cloned()
                .collect();
            self.body = Some(ResumableBody::new(
                link,
                &self.sources,
                self.compiler.translations.has_name_tables(),
                header_warning_diagnostics,
            ));
            if self
                .body
                .as_ref()
                .is_some_and(|body| body.sources.is_empty())
            {
                self.assemble_completed_body(None)?;
                return Ok(None);
            }
        }
        let body = self.body.as_ref().expect("body session");
        if body.source_cursor < body.sources.len() {
            let (index, _descriptor) = &body.sources[body.source_cursor];
            return Ok(Some(crate::CompileSourceRequest {
                index: *index,
                final_pass: true,
            }));
        }
        Ok(None)
    }

    pub(crate) fn source_id_for_request(&self, provider_index: usize) -> u32 {
        if self.pending_hotkey {
            if self
                .hotkey
                .as_ref()
                .is_some_and(|(index, _)| *index == provider_index)
            {
                return self.sources.len() as u32;
            }
        } else if let Some(index) = self
            .sources
            .iter()
            .position(|(index, _)| *index == provider_index)
        {
            return index as u32;
        }
        provider_index as u32
    }

    pub(crate) fn supply_source(
        &mut self,
        index: usize,
        text: String,
    ) -> Result<(), Vec<Diagnostic>> {
        self.supply_source_inner(index, text, None)
    }

    pub(crate) fn supply_source_with_progress(
        &mut self,
        index: usize,
        text: String,
        progress: &mut dyn FnMut(crate::CompileProgress),
    ) -> Result<(), Vec<Diagnostic>> {
        let result = self.supply_source_inner(index, text, Some(progress));
        for event in self.drain_progress() {
            progress(event);
        }
        result
    }

    fn supply_source_inner(
        &mut self,
        index: usize,
        text: String,
        progress: Option<&mut dyn FnMut(crate::CompileProgress)>,
    ) -> Result<(), Vec<Diagnostic>> {
        if self.result.is_some() {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "source supplied after compilation completed",
                crate::Span::default(),
            )]);
        }
        if self.pending_hotkey {
            let (expected, descriptor) = self.hotkey.as_ref().expect("hotkey request");
            if *expected != index {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "unexpected hotkey source index",
                    crate::Span::default(),
                )]);
            }
            if text.len() as u64 != descriptor.bytes {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_SIZE",
                    format!(
                        "{} reports {} bytes but its descriptor declares {}",
                        descriptor.path,
                        text.len(),
                        descriptor.bytes
                    ),
                    crate::Span::line(self.sources.len() as u32, 1, 0),
                )]);
            }
            self.compiler.hotkey_source = Some(crate::ProgramSource {
                path: descriptor.path.clone(),
                text,
                layer: descriptor.layer,
            });
            self.pending_hotkey = false;
            return Ok(());
        }
        if let Some(frontend) = self.frontend.as_mut() {
            let Some(source_index) = frontend.pending_source() else {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "unexpected frontend source index",
                    crate::Span::default(),
                )]);
            };
            if self
                .sources
                .get(source_index)
                .map(|(provider_index, _)| *provider_index)
                != Some(index)
            {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "unexpected frontend source index",
                    crate::Span::default(),
                )]);
            }
            frontend.supply_source(text)?;
            self.progress.push(crate::CompileProgress {
                phase: crate::CompilePhase::Headers,
                completed: frontend.completed_sources(),
                total: frontend.total_sources(),
                retained_source_bytes: 0,
                instruction_count: 0,
            });
            return Ok(());
        }
        let body = self.body.as_mut().expect("body session");
        let bytes = body
            .sources
            .get(body.source_cursor)
            .map_or(0, |(_, source)| source.bytes);
        body.supply(&mut self.compiler, index, text)?;
        body.remaining_source_bytes -= bytes;
        self.progress.push(crate::CompileProgress {
            phase: crate::CompilePhase::Bodies,
            completed: body.source_cursor as u32,
            total: body.sources.len() as u32,
            retained_source_bytes: body.remaining_source_bytes,
            instruction_count: body.code.len() as u32,
        });
        if body.source_cursor == body.sources.len() {
            self.assemble_completed_body(progress)?;
        }
        Ok(())
    }

    fn assemble_completed_body(
        &mut self,
        mut progress: Option<&mut dyn FnMut(crate::CompileProgress)>,
    ) -> Result<(), Vec<Diagnostic>> {
        let body = self.body.take().expect("body session");
        let hotkey_source_index = self.hotkey.as_ref().map(|(index, _)| *index);
        let hotkey = self
            .compiler
            .hotkey_source
            .as_ref()
            .map(|source| crate::hotkey::compile(source, body.sources.len() as u32))
            .transpose()
            .map_err(|diagnostic| vec![diagnostic])?;
        let profile = self.compiler.profile;
        let compiler = std::mem::replace(&mut self.compiler, Compiler::new(profile));
        let mut queued_progress = Vec::new();
        if let Some(progress) = progress.as_deref_mut() {
            for event in std::mem::take(&mut self.progress) {
                progress(event);
            }
        }
        let result = {
            let mut report_progress = |event| {
                if let Some(progress) = progress.as_deref_mut() {
                    progress(event);
                } else {
                    queued_progress.push(event);
                }
            };
            compiler.assemble_phase(
                body.assembly_input(hotkey, hotkey_source_index),
                &mut report_progress,
            )
        };
        self.result = Some(result);
        self.progress.extend(queued_progress);
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> Result<crate::Program, Vec<Diagnostic>> {
        self.result.take().unwrap_or_else(|| {
            Err(vec![Diagnostic::error(
                "E_SOURCE_PENDING",
                "resumable compilation ended before all sources were supplied",
                crate::Span::default(),
            )])
        })
    }
}

impl ResumableBody {
    fn new(
        link: LinkPhase,
        sources: &[(usize, crate::CompileSourceDescriptor)],
        translations_enabled: bool,
        header_warning_diagnostics: HashSet<crate::Diagnostic>,
    ) -> Self {
        let LinkPhase {
            preprocessor,
            source_identities,
            program_id,
            source_metadata,
            source_bytes,
            macro_names,
            skipped_functions,
            public_variable_names,
            functions,
            function_ids,
            resolved_names,
            return_types,
            dispatch_chains,
        } = link;
        let mut preprocessor = preprocessor;
        preprocessor.reset_header_macros();
        let skipped_ids = skipped_functions
            .iter()
            .map(|item| (item.span, item.source_name.clone()))
            .collect();
        let indexed_skipped = skipped_functions.len();
        Self {
            sources: sources.to_vec(),
            source_cursor: 0,
            remaining_source_bytes: sources.iter().map(|(_, source)| source.bytes).sum(),
            header_warning_diagnostics,
            source_identities,
            preprocessor,
            function_ids,
            resolved_names,
            return_types,
            functions,
            skipped_functions,
            skipped_ids,
            indexed_skipped,
            code: super::CodeBuffer::new(),
            source_bytes,
            program_id,
            source_metadata,
            macro_names,
            public_variable_names,
            dispatch_chains,
            translations_enabled,
        }
    }

    fn supply(
        &mut self,
        compiler: &mut Compiler,
        index: usize,
        text: String,
    ) -> Result<(), Vec<Diagnostic>> {
        let Some((expected, descriptor)) = self.sources.get(self.source_cursor) else {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "body source supplied after all sources were consumed",
                crate::Span::default(),
            )]);
        };
        if *expected != index {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "unexpected body source index",
                crate::Span::default(),
            )]);
        }
        let source_bytes = text.len() as u64;
        let source_digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let identity = self
            .source_identities
            .get(self.source_cursor)
            .ok_or_else(|| {
                vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "body source identity is missing",
                    crate::Span::line(self.source_cursor as u32, 1, 0),
                )]
            })?;
        if source_bytes != identity.bytes || source_digest != identity.digest {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_CHANGED",
                format!("{} changed between compiler passes", descriptor.path),
                crate::Span::line(self.source_cursor as u32, 1, 0),
            )]);
        }
        let mut diagnostics = Vec::new();
        let source = self.preprocessor.process(
            self.source_cursor as u32,
            crate::ProgramSource {
                path: descriptor.path.clone(),
                text,
                layer: descriptor.layer,
            },
            &mut diagnostics,
        );
        if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::Severity::Error)
        {
            return Err(diagnostics);
        }
        compiler
            .account_expanded_source(
                source.text.len(),
                crate::Span::line(self.source_cursor as u32, 1, 0),
            )
            .map_err(|error| vec![error])?;
        let body = crate::frontend::lower_body_source(
            self.source_cursor as u32,
            &source,
            compiler.project_config.runtime_flag("IgnoreCase"),
            compiler.project_config.runtime_flag("SystemAllowFullSpace"),
            compiler.project_config.runtime_flag("CompatiErrorLine"),
            self.translations_enabled,
        )?;
        drop(source);
        for diagnostic in body.diagnostics {
            if matches!(
                diagnostic.code.as_str(),
                "W_FUNCTION_SKIPPED" | "W_DIRECTIVE_SIZE" | "W_DIRECTIVE_SIZE_DUPLICATE"
            ) && self.header_warning_diagnostics.contains(&diagnostic)
            {
                continue;
            }
            compiler.diagnostics.push(diagnostic);
        }
        self.skipped_ids.extend(
            self.skipped_functions[self.indexed_skipped..]
                .iter()
                .map(|item| (item.span, item.source_name.clone())),
        );
        for skipped in body.skipped_functions {
            if let Some(function_index) = self.function_ids.get(
                &self.functions,
                skipped.span.source,
                skipped.span.line,
                skipped.span.column,
                &skipped.source_name,
            ) {
                self.functions[function_index].callable = false;
            }
            if self
                .skipped_ids
                .insert((skipped.span, skipped.source_name.clone()))
            {
                self.skipped_functions.push(skipped);
            }
        }
        self.indexed_skipped = self.skipped_functions.len();
        for mut function in body.functions {
            let Some(function_index) = self.function_ids.get(
                &self.functions,
                function.source,
                function.span.line,
                function.span.column,
                &function.source_name,
            ) else {
                return Err(vec![Diagnostic::error(
                    "E_STREAM_FUNCTION_LINK",
                    format!(
                        "function {} was not present during the header pass",
                        function.name
                    ),
                    function.span,
                )]);
            };
            compiler.prepare_function_layout(
                function_index,
                &mut function,
                &mut self.functions,
                &mut self.skipped_functions,
            );
            let local_aliases = self.functions[function_index]
                .local_variables
                .iter()
                .zip(self.functions[function_index].local_names.iter())
                .filter(|(variable, name)| {
                    !(matches!(name.as_str(), "ARG" | "ARGS")
                        && compiler.global_declaration_names.contains(*name)
                        && compiler.variables.get(**variable).is_some_and(|name| {
                            crate::variable::qualified_local_layout(name).is_some()
                        }))
                })
                .map(|(variable, name)| (compiler.variable_name_key(name), *variable))
                .collect::<NameMap<_, _>>();
            compiler.aliases = local_aliases;
            let entry = self.code.len() as u32;
            let diagnostic_start = compiler.diagnostics.len();
            if self.functions[function_index].callable {
                let (labels, temporary_ids) = compiler
                    .compile_function(
                        function_index as crate::FunctionId,
                        &function,
                        &self.resolved_names,
                        &self.return_types,
                        &mut self.code,
                    )
                    .map_err(|()| instruction_limit_diagnostics(function.span))?;
                self.functions[function_index].labels = labels;
                self.functions[function_index].temporary_variables = temporary_ids;
                if compiler.isolate_function_errors(
                    &function.name,
                    &function.source_name,
                    function.span,
                    diagnostic_start,
                    &mut self.skipped_functions,
                ) {
                    self.functions[function_index].callable = false;
                    self.functions[function_index].labels.clear();
                    self.code.truncate(entry as usize);
                    compiler.builtin_sites.retain(|(pc, _)| *pc < entry);
                }
            }
            if self.code.len() >= crate::MAX_COMPILE_INSTRUCTIONS {
                return Err(instruction_limit_diagnostics(function.span));
            }
            self.code.push(Instruction::Return {
                values: Arc::from([]),
                function_value: function.return_type.is_some(),
                span: function.span,
            });
            self.functions[function_index].entry = entry;
            self.functions[function_index].end = self.code.len() as u32;
        }
        self.source_cursor += 1;
        Ok(())
    }

    fn assembly_input(
        self,
        hotkey: Option<crate::HotkeyProgram>,
        hotkey_source_index: Option<usize>,
    ) -> AssemblyInput {
        let ResumableBody {
            translations_enabled: _,
            preprocessor,
            header_warning_diagnostics: _,
            source_identities: _,
            sources,
            source_cursor: _,
            remaining_source_bytes: _,
            function_ids,
            resolved_names,
            return_types,
            functions,
            skipped_functions,
            skipped_ids: _,
            indexed_skipped: _,
            code,
            source_bytes,
            program_id,
            source_metadata,
            macro_names,
            public_variable_names,
            dispatch_chains,
        } = self;
        drop((preprocessor, sources, function_ids, return_types));
        AssemblyInput {
            program_id,
            source_metadata,
            hotkey,
            hotkey_source_index,
            macro_names,
            public_variable_names,
            functions,
            dispatch_chains,
            code: code.into_store(),
            skipped_functions,
            source_bytes,
            resolved_names,
        }
    }
}

impl Compiler {
    fn index_name_provenance(&self, public_names: &[String]) -> crate::IndexNameProvenance {
        if self.index_names.is_empty() {
            return crate::IndexNameProvenance::default();
        }
        let declarations = public_names
            .iter()
            .filter_map(|name| {
                let key = self.variable_name_key(name);
                self.global_declaration_names
                    .contains(&key)
                    .then_some((key, name.as_str()))
            })
            .collect::<HashMap<_, _>>();
        let mut declarations_by_file = HashMap::<String, Vec<crate::VariableId>>::new();
        if self.project_config.use_erd {
            for (name, spelling) in &declarations {
                if let Some(variable) = self.variables.id(name) {
                    declarations_by_file
                        .entry(crate::identifier::key_preserving_whitespace(spelling))
                        .or_default()
                        .push(variable);
                }
            }
        }
        let mut primary = Vec::new();
        let mut erd = HashMap::<(crate::VariableId, u32), Vec<crate::ErdIndexEntry>>::new();
        for entry in &self.index_names {
            if entry.name.is_empty() || entry.index < 0 {
                continue;
            }
            let origin = super::index_name_origin(entry, &self.project_config);
            if origin == super::IndexNameOrigin::Ignored {
                continue;
            }
            if origin == super::IndexNameOrigin::Erd
                && self.project_config.use_erd
                && crate::project_data_format(&entry.source)
                    .is_some_and(|format| format.id == "erd-index")
            {
                let filename = entry
                    .source
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&entry.source);
                let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
                let (base, suffix) = stem
                    .rsplit_once('@')
                    .map_or((stem, None), |(base, suffix)| (base, Some(suffix)));
                let dimension = match suffix {
                    Some(value) => match value
                        .parse::<u32>()
                        .ok()
                        .and_then(|value| value.checked_sub(1))
                    {
                        Some(value) => value,
                        None => continue,
                    },
                    None => 0,
                };
                if let Some(variables) =
                    declarations_by_file.get(&crate::identifier::key_preserving_whitespace(base))
                {
                    for &variable in variables {
                        let Some(name) = self.variables.get(variable) else {
                            continue;
                        };
                        let Some(layout) = self.declaration_layouts.get(name) else {
                            continue;
                        };
                        if (layout.dimensions.len() == 1) != suffix.is_none()
                            || layout
                                .dimensions
                                .get(dimension as usize)
                                .is_none_or(|size| entry.index >= i64::from(*size))
                        {
                            continue;
                        }
                        erd.entry((variable, dimension))
                            .or_default()
                            .push(crate::ErdIndexEntry {
                                name: entry.name.clone(),
                                index: entry.index,
                            });
                    }
                }
                continue;
            }
            let name = self.variable_name_key(&entry.variable);
            let Some(variable) = self.variables.id(&name) else {
                continue;
            };
            let (dimensions, character) = if let Some(layout) = self.declaration_layouts.get(&name)
            {
                (layout.dimensions.as_slice(), layout.character)
            } else {
                let builtin = (self.project_config.runtime_flag("IgnoreCase")
                    || name == name.to_uppercase())
                .then(|| crate::variable(&name))
                .flatten();
                let Some(builtin) = builtin else {
                    continue;
                };
                (builtin.dimensions, builtin.character)
            };
            if entry.dimension as usize >= dimensions.len() {
                continue;
            }
            if origin == super::IndexNameOrigin::Primary {
                primary.push(crate::LinkedIndexName {
                    variable,
                    dimension: entry.dimension + u32::from(character),
                    name: entry.name.clone(),
                    index: entry.index,
                });
            } else if self.project_config.use_erd && declarations.contains_key(&name) {
                if dimensions
                    .get(entry.dimension as usize)
                    .is_none_or(|size| entry.index >= i64::from(*size))
                {
                    continue;
                }
                erd.entry((variable, entry.dimension))
                    .or_default()
                    .push(crate::ErdIndexEntry {
                        name: entry.name.clone(),
                        index: entry.index,
                    });
            }
        }
        let mut erd = erd
            .into_iter()
            .filter_map(|((variable, dimension), mut entries)| {
                let key = self.variables.get(variable)?;
                let declaration = declarations.get(key)?;
                let layout = self.declaration_layouts.get(key)?;
                let name = if layout.dimensions.len() == 1 {
                    (*declaration).to_owned()
                } else {
                    format!("{declaration}@{}", dimension + 1)
                };
                entries.sort_by(|left, right| left.name.cmp(&right.name));
                entries.dedup_by(|left, right| left.name == right.name);
                Some(crate::ErdIndexDictionary { name, entries })
            })
            .collect::<Vec<_>>();
        erd.sort_by(|left, right| left.name.cmp(&right.name));
        crate::IndexNameProvenance { primary, erd }
    }

    fn link_phase(
        &mut self,
        frontend: crate::frontend::StreamingFrontendOutput,
    ) -> Result<LinkPhase, Vec<Diagnostic>> {
        let preprocessor = frontend.preprocessor;
        let source_identities = frontend.source_identities;
        self.source_macros = preprocessor.body_macros();
        let program_id = program_id_from_fingerprints(
            semantic_mode(self.profile, self.debug_mode),
            &frontend.fingerprints,
            ProjectIdentity {
                initial_variables: &self.initial_variables,
                character_templates: &self.character_templates,
                index_names: &self.index_names,
                extended_data: &self.extended_data,
                translations: &self.translations,
                renames: &self.renames,
                hotkey_source: self.hotkey_source.as_ref(),
                gamebase_version_defined: self.gamebase_version_defined,
            },
            &self.project_config,
        );
        let source_metadata = frontend.source_metadata;
        let source_bytes = frontend
            .source_bytes
            .checked_add(
                self.hotkey_source
                    .as_ref()
                    .map_or(0, |source| source.text.len() as u64),
            )
            .ok_or_else(source_size_diagnostics)?;
        let macro_names = frontend.macro_names;
        let skipped_functions = frontend.skipped_functions;
        self.diagnostics.extend(frontend.diagnostics);
        let mut hir = frontend.hir;
        self.validate_save_declarations(&hir.declarations);
        let mut public_variable_names = crate::variable::ENUMERABLE_VARIABLES
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        let mut public_variable_set = public_variable_names
            .iter()
            .map(|name| self.variable_name_key(name))
            .collect::<HashSet<_>>();
        for initial in &self.initial_variables {
            let name = self.variable_name_key(&initial.name);
            self.variables.intern(name.clone());
            if initial.dimensions.is_some() || initial.forbidden {
                let mut layout = crate::variable(&name)
                    .filter(|_| {
                        self.project_config.runtime_flag("IgnoreCase")
                            || name == name.to_uppercase()
                    })
                    .map(crate::VariableLayout::from)
                    .unwrap_or_default();
                if let Some(dimensions) = &initial.dimensions {
                    layout.dimensions.clone_from(dimensions);
                }
                layout.forbidden = initial.forbidden;
                self.declaration_layouts.insert(name, Box::new(layout));
            }
        }
        for template in &self.character_templates {
            for value in &template.values {
                let name = self.variable_name_key(&value.name);
                self.variables.intern(name);
            }
        }
        for declaration in &hir.declarations {
            let name = self.variable_name_key(&declaration.source_name);
            self.global_declaration_names.insert(name.clone());
            self.variables.intern(name.clone());
            if public_variable_set.insert(name.clone()) {
                public_variable_names.push(declaration.source_name.clone());
            }
            let layout = Self::declaration_header(declaration);
            if self
                .declaration_layouts
                .insert(name, Box::new(layout))
                .is_some()
            {
                self.diagnostics.push(Diagnostic::warning(
                    "W_DUPLICATE_VARIABLE",
                    format!(
                        "{} replaces an earlier variable declaration",
                        declaration.name
                    ),
                    declaration.span,
                ));
            }
        }
        self.resolve_index_names();
        if hir.functions.len() > crate::MAX_COMPILE_FUNCTIONS {
            return Err(vec![Diagnostic::error(
                "E_COMPILE_LIMIT",
                format!(
                    "function count exceeds the supported {} limit",
                    crate::MAX_COMPILE_FUNCTIONS
                ),
                Span::default(),
            )]);
        }
        let hir_variable_count = hir
            .functions
            .iter()
            .map(|function| function.declarations.len())
            .sum::<usize>();
        if self
            .variables
            .values()
            .len()
            .saturating_add(hir_variable_count)
            > crate::MAX_COMPILE_VARIABLES
        {
            return Err(vec![Diagnostic::error(
                "E_COMPILE_LIMIT",
                format!(
                    "variable count exceeds the supported {} limit",
                    crate::MAX_COMPILE_VARIABLES
                ),
                Span::default(),
            )]);
        }
        let mut linked = crate::linker::link_functions(&hir, &self.project_config);
        self.diagnostics.append(&mut linked.diagnostics);
        let functions = linked.functions;
        self.prepare_qualified_local_slots(&functions);
        let local_variable_count = functions
            .iter()
            .map(|function| function.local_variables.len())
            .sum::<usize>();
        if self
            .variables
            .values()
            .len()
            .saturating_add(local_variable_count)
            > crate::MAX_COMPILE_VARIABLES
        {
            return Err(vec![Diagnostic::error(
                "E_COMPILE_LIMIT",
                format!(
                    "variable count exceeds the supported {} limit",
                    crate::MAX_COMPILE_VARIABLES
                ),
                Span::default(),
            )]);
        }
        let function_ids = FunctionIdIndex::new(&functions);
        let resolved_names = linked.names;
        let return_types = linked.return_types;
        let dispatch_chains = linked.dispatch_chains;
        self.expression_functions = resolved_names
            .iter()
            .filter(|(_, id)| return_types.get(**id as usize).is_some_and(Option::is_some))
            .map(|(name, id)| (name.clone(), *id))
            .collect();
        let mut seen_declarations = HashSet::new();
        let mut scalar_constants = hir
            .declarations
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, declaration)| {
                seen_declarations.insert(self.variable_name_key(&declaration.source_name))
                    && declaration.constant
                    && declaration
                        .dimension_expressions
                        .iter()
                        .all(Option::is_none)
                    && declaration.dimensions.iter().product::<u32>()
                        == declaration.initial_values.len() as u32
            })
            .map(|(index, declaration)| (self.variable_name_key(&declaration.source_name), index))
            .collect::<Vec<_>>();
        scalar_constants.reverse();
        for (name, index) in &scalar_constants {
            let declaration = &hir.declarations[*index];
            self.compile_declaration_initializers(name, declaration, None, false);
        }
        let scalar_constant_names = scalar_constants
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        let scalar_constant_set = scalar_constant_names
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        self.fold_dimension_constants(&scalar_constant_names);
        let mut seen_constants = HashSet::new();
        let mut dimension_constants = hir
            .declarations
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, declaration)| {
                seen_constants.insert(self.variable_name_key(&declaration.source_name))
                    && declaration.constant
            })
            .map(|(index, declaration)| (self.variable_name_key(&declaration.source_name), index))
            .collect::<Vec<_>>();
        dimension_constants.reverse();
        for (name, index) in &dimension_constants {
            if !scalar_constant_set.contains(name) {
                let diagnostic_count = self.diagnostics.len();
                self.compile_declaration_initializers(name, &hir.declarations[*index], None, false);
                self.diagnostics.truncate(diagnostic_count);
            }
        }
        let dimension_constant_names = dimension_constants
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let initial_dimension_constants = self.dimension_constant_values(&dimension_constant_names);
        let mut declaration_indices = HashMap::new();
        for (index, declaration) in hir.declarations.iter().enumerate() {
            declaration_indices.insert(self.variable_name_key(&declaration.source_name), index);
        }
        let winning = hir
            .declarations
            .iter()
            .enumerate()
            .map(|(index, declaration)| {
                declaration_indices.get(&self.variable_name_key(&declaration.source_name))
                    == Some(&index)
            })
            .collect::<Vec<_>>();
        let mut dependents = vec![Vec::new(); hir.declarations.len()];
        let mut indegree = vec![0_usize; hir.declarations.len()];
        let constant_declarations = hir
            .declarations
            .iter()
            .map(|declaration| declaration.constant)
            .collect::<Vec<_>>();
        for (index, declaration) in hir.declarations.iter().enumerate() {
            if !winning[index] {
                continue;
            }
            let mut dependencies = if declaration.constant {
                self.constant_initializer_dependencies(
                    &self.variable_name_key(&declaration.source_name),
                    &initial_dimension_constants,
                )
            } else {
                HashSet::new()
            };
            for expression in declaration.dimension_expressions.iter().flatten() {
                let Ok(code) =
                    self.compile_dimension_expression(expression, None, declaration.span)
                else {
                    continue;
                };
                dependencies
                    .extend(self.dimension_dependency_names(&code, &initial_dimension_constants));
            }
            for dependency in dependencies {
                if let Some(&dependency_index) =
                    declaration_indices.get(&self.variable_name_key(&dependency))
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
                .filter_map(|(index, &degree)| (winning[index] && degree == 0).then_some(index)),
        );
        let mut initial_order = Vec::with_capacity(hir.declarations.len());
        while let Some(index) = ready.pop_front() {
            initial_order.push(index);
            for &dependent in &dependents[index] {
                indegree[dependent] -= 1;
                if indegree[dependent] == 0 {
                    ready.push_back(dependent);
                }
            }
        }
        if initial_order.len() != declaration_indices.len() {
            let mut in_order = vec![false; hir.declarations.len()];
            for &index in &initial_order {
                in_order[index] = true;
            }
            initial_order.extend(
                (0..hir.declarations.len()).filter(|index| winning[*index] && !in_order[*index]),
            );
        }
        let mut dimension_constants = Some(initial_dimension_constants);
        let mut pending = VecDeque::from_iter(initial_order);
        let mut queued = winning.clone();
        let mut last_changed = vec![false; hir.declarations.len()];
        let evaluation_limit = hir.declarations.len().saturating_mul(4).saturating_add(16);
        let mut evaluations = 0;
        while let Some(index) = pending.pop_front() {
            queued[index] = false;
            evaluations += 1;
            let constants = dimension_constants
                .get_or_insert_with(|| self.dimension_constant_values(&dimension_constant_names));
            let mut dynamic_dependencies =
                self.compile_dimension_dependencies(&hir.declarations[index], None, constants);
            if hir.declarations[index].constant {
                dynamic_dependencies.extend(self.constant_initializer_dependencies(
                    &self.variable_name_key(&hir.declarations[index].source_name),
                    constants,
                ));
            }
            for dependency in dynamic_dependencies {
                if let Some(&dependency_index) =
                    declaration_indices.get(&self.variable_name_key(&dependency))
                {
                    Self::insert_dimension_dependency(&mut dependents, dependency_index, index);
                }
            }
            let declaration = &mut hir.declarations[index];
            let changed = self.resolve_declaration_dimensions(declaration, None, false, constants);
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
            let name = self.variable_name_key(&declaration.source_name);
            if let Some(layout) = self.declaration_layouts.get_mut(&name) {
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
            for (index, declaration) in hir.declarations.iter().enumerate() {
                if cyclic[index] && last_changed[index] {
                    self.diagnostics.push(Diagnostic::error(
                        "E_DECLARATION_DIMENSION",
                        format!("{} dimension resolution did not converge", declaration.name),
                        declaration.span,
                    ));
                }
            }
        }
        for (index, declaration) in hir.declarations.iter_mut().enumerate() {
            let constants = dimension_constants
                .get_or_insert_with(|| self.dimension_constant_values(&dimension_constant_names));
            let changed = self.resolve_declaration_dimensions(declaration, None, true, constants);
            if !winning[index] {
                continue;
            }
            let name = self.variable_name_key(&declaration.source_name);
            if let Some(layout) = self.declaration_layouts.get_mut(&name) {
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
        self.fold_global_constants(&scalar_constant_names);
        for (index, declaration) in hir.declarations.iter_mut().enumerate() {
            let name = self.variable_name_key(&declaration.source_name);
            let saved = if !winning[index] {
                self.declaration_layouts.get_mut(&name).map(|layout| {
                    (
                        std::mem::take(&mut layout.dimensions),
                        std::mem::take(&mut layout.initial_values),
                    )
                })
            } else {
                None
            };
            if let Some(layout) = self.declaration_layouts.get_mut(&name) {
                layout.dimensions.clone_from(&declaration.dimensions);
            }
            if !scalar_constant_set.contains(&name) {
                self.compile_declaration_initializers(&name, declaration, None, true);
            }
            if let Some((dimensions, initial_values)) = saved
                && let Some(layout) = self.declaration_layouts.get_mut(&name)
            {
                layout.dimensions = dimensions;
                layout.initial_values = initial_values;
            }
        }
        drop((hir, scalar_constants, scalar_constant_names));
        Ok(LinkPhase {
            preprocessor,
            source_identities,
            program_id,
            source_metadata,
            source_bytes,
            macro_names,
            skipped_functions,
            public_variable_names,
            functions,
            function_ids,
            resolved_names,
            return_types,
            dispatch_chains,
        })
    }
    fn assemble_phase(
        mut self,
        input: AssemblyInput,
        progress: &mut dyn FnMut(crate::CompileProgress),
    ) -> Result<Program, Vec<Diagnostic>> {
        let AssemblyInput {
            program_id,
            mut source_metadata,
            hotkey,
            hotkey_source_index,
            macro_names,
            public_variable_names,
            mut functions,
            mut dispatch_chains,
            mut code,
            skipped_functions,
            source_bytes,
            resolved_names,
        } = input;
        let hotkey_instruction_count = hotkey.as_ref().map_or(0, |program| program.code.len());
        let instruction_count = code.len().saturating_add(hotkey_instruction_count);
        if instruction_count > crate::MAX_COMPILE_INSTRUCTIONS {
            let span = hotkey
                .as_ref()
                .and_then(|program| program.code.last())
                .map(brera_model::__internal::hotkey_span)
                .unwrap_or_default();
            return Err(instruction_limit_diagnostics(span));
        }
        let link_total = functions.len() as u32;
        progress(crate::CompileProgress {
            phase: crate::CompilePhase::Link,
            completed: 0,
            total: link_total,
            retained_source_bytes: 0,
            instruction_count: instruction_count as u32,
        });
        let (chains, redirects) =
            callable_dispatch_chains(dispatch_chains, &mut functions, &self.project_config);
        dispatch_chains = chains;
        redirect_event_targets(&mut code, &redirects);
        if self
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::Severity::Error)
        {
            return Err(self.diagnostics);
        }
        let entry = resolved_names
            .get("SYSTEM_TITLE")
            .copied()
            .filter(|function| functions[*function as usize].callable);
        let initial_variables = std::mem::take(&mut self.initial_variables)
            .into_iter()
            .filter_map(|initial| {
                initial.value.map(|value| {
                    let name = self.variable_name_key(&initial.name);
                    let variable = self.variables.intern(name);
                    crate::LinkedInitialVariable {
                        variable,
                        indices: initial.indices,
                        value,
                    }
                })
            })
            .collect();
        let character_templates = std::mem::take(&mut self.character_templates)
            .into_iter()
            .map(|template| crate::LinkedCharacterTemplate {
                no: template.no,
                csv_no: template.csv_no,
                special: template.special,
                values: template
                    .values
                    .into_iter()
                    .filter_map(|value| {
                        value.value.map(|initial| {
                            let name = self.variable_name_key(&value.name);
                            let variable = self.variables.intern(name);
                            crate::LinkedInitialVariable {
                                variable,
                                indices: value.indices,
                                value: initial,
                            }
                        })
                    })
                    .collect(),
            })
            .collect();
        let mut provenance = self.index_name_provenance(&public_variable_names);
        let mut index_names = Vec::new();
        let mut seen_index_names = HashSet::new();
        for entry in std::mem::take(&mut self.index_names) {
            let variable_name = self.variable_name_key(&entry.variable);
            let Some(variable) = self.variables.id(&variable_name) else {
                continue;
            };
            let character = self
                .declaration_layouts
                .get(&variable_name)
                .map(|layout| layout.character)
                .or_else(|| {
                    (self.project_config.runtime_flag("IgnoreCase")
                        || variable_name == variable_name.to_uppercase())
                    .then(|| crate::variable(&variable_name))
                    .flatten()
                    .map(|layout| layout.character)
                })
                .unwrap_or(false);
            let dimension = entry.dimension + u32::from(character);
            let name_key = entry.name.clone();
            if self
                .resolved_index_names
                .get(&(variable, dimension as usize))
                .and_then(|entries| entries.get(&name_key))
                != Some(&entry.index)
                || !seen_index_names.insert((variable, dimension, name_key))
            {
                continue;
            }
            index_names.push(crate::LinkedIndexName {
                variable,
                dimension,
                name: entry.name,
                index: entry.index,
            });
        }
        index_names.sort_by_key(|entry| (entry.variable, entry.dimension, entry.index));
        drop(seen_index_names);
        drop(std::mem::take(&mut self.resolved_index_names));
        let ignore_case = self.project_config.runtime_flag("IgnoreCase");
        for variable in crate::VARIABLES {
            self.variables.intern_upper(variable.name);
        }
        if let Some(cdflag) = self.variables.id("CDFLAG") {
            let names = [
                self.variables.id("CDFLAGNAME1"),
                self.variables.id("CDFLAGNAME2"),
            ];
            let additional = provenance
                .primary
                .iter()
                .filter_map(|entry| {
                    if entry.variable != cdflag {
                        return None;
                    }
                    let index = entry.dimension.checked_sub(1)? as usize;
                    let variable = names.get(index).copied().flatten()?;
                    Some(crate::LinkedIndexName {
                        variable,
                        dimension: 0,
                        name: entry.name.clone(),
                        index: entry.index,
                    })
                })
                .collect::<Vec<_>>();
            provenance.primary.extend(additional);
        }
        provenance.primary.sort_by(|left, right| {
            (left.variable, &left.name, left.dimension).cmp(&(
                right.variable,
                &right.name,
                right.dimension,
            ))
        });
        provenance.primary.dedup_by(|left, right| {
            left.variable == right.variable
                && left.name == right.name
                && left.dimension == right.dimension
        });
        let index_name_provenance = provenance;
        let mut variables = self.variables.into_values();
        if variables.len() > crate::MAX_COMPILE_VARIABLES {
            return Err(vec![Diagnostic::error(
                "E_COMPILE_LIMIT",
                format!(
                    "variable count exceeds the supported {} limit",
                    crate::MAX_COMPILE_VARIABLES
                ),
                Span::default(),
            )]);
        }
        let mut declaration_layouts = std::mem::take(&mut self.declaration_layouts);
        let variable_layouts = variables
            .iter()
            .map(|name| {
                declaration_layouts
                    .remove(name)
                    .map(|layout| *layout)
                    .or_else(|| {
                        (ignore_case || name.as_str() == name.to_uppercase())
                            .then(|| crate::variable(name))
                            .flatten()
                            .map(crate::VariableLayout::from)
                    })
                    .or_else(|| crate::variable::qualified_local_layout(name))
                    .unwrap_or_else(|| crate::VariableLayout {
                        dynamic: true,
                        ..crate::VariableLayout::default()
                    })
            })
            .collect();
        let occupied = variables.iter().map(String::as_str).collect::<HashSet<_>>();
        let renames = functions
            .iter()
            .flat_map(|function| &function.temporary_variables)
            .filter_map(|&id| {
                let name = variables.get(id as usize)?;
                let plain = name.strip_suffix('\0')?;
                (!occupied.contains(plain)).then(|| (id, plain.to_owned()))
            })
            .collect::<Vec<_>>();
        drop(occupied);
        for (id, name) in renames {
            variables[id as usize] = name;
        }
        drop(declaration_layouts);
        drop(std::mem::take(&mut self.aliases));
        drop(std::mem::take(&mut self.expression_functions));
        if let Some(source) = &self.hotkey_source {
            source_metadata.push_source(hotkey_source_index.expect("hotkey source index"), source);
        }
        let source_count = source_metadata.len() as u32;
        let (sources, source_layers, source_order) = source_metadata.into_program_parts();
        let compile_stats = crate::CompileStats {
            source_count,
            source_bytes,
            function_count: functions.len() as u32,
            callable_functions: functions
                .iter()
                .filter(|function| function.callable)
                .count() as u32,
            skipped_functions: skipped_functions.len() as u32,
            instruction_count: instruction_count as u32,
        };
        let mut strings = self.strings.into_values();
        strings.shrink_to_fit();
        self.builtin_sites.shrink_to_fit();
        for function in &mut functions {
            function.local_names.shrink_to_fit();
            function.local_variables.shrink_to_fit();
        }
        functions.shrink_to_fit();
        self.translation_contexts
            .sort_unstable_by_key(|context| (context.source, context.line));
        self.translation_contexts
            .dedup_by_key(|context| (context.source, context.line));
        self.translations.source_contexts = std::mem::take(&mut self.translation_contexts);
        let mut program = Program {
            program_id,
            profile: self.profile,
            debug_mode: self.debug_mode,
            gamebase_version_defined: self.gamebase_version_defined,
            project_config: self.project_config,
            sources,
            source_layers,
            source_order,
            hotkey,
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
            extended_data: self.extended_data,
            translations: self.translations,
            strings,
            code,
            entry,
            builtin_usage: self.builtin_usage.into_iter().collect(),
            builtin_sites: self.builtin_sites,
            compile_approximations: self.compile_approximations,
            skipped_functions,
            compile_stats,
            diagnostics: self
                .diagnostics
                .into_iter()
                .filter(|diagnostic| diagnostic.severity == crate::Severity::Warning)
                .collect(),
        };
        let internal_types = program
            .code
            .iter()
            .filter_map(|instruction| match instruction {
                Instruction::SetInternal {
                    variable, value, ..
                } => Some((
                    *variable,
                    brera_model::infer_expression_type(&program, value),
                )),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (variable, value_type) in internal_types
            .into_iter()
            .filter_map(|(variable, value)| value.map(|value| (variable, value)))
        {
            if let Some(layout) = program.variable_layouts.get_mut(variable as usize) {
                layout.value_type = value_type;
            }
        }
        progress(crate::CompileProgress {
            phase: crate::CompilePhase::Link,
            completed: link_total,
            total: link_total,
            retained_source_bytes: 0,
            instruction_count: instruction_count as u32,
        });
        progress(crate::CompileProgress {
            phase: crate::CompilePhase::Verify,
            completed: 0,
            total: instruction_count as u32,
            retained_source_bytes: 0,
            instruction_count: instruction_count as u32,
        });
        let mut diagnostics = crate::verify_program(&program);
        if !self.deferred_line_errors.is_empty() {
            let spans = program
                .code
                .iter()
                .map(Instruction::span)
                .collect::<HashSet<_>>();
            diagnostics.extend(
                self.deferred_line_errors
                    .iter()
                    .filter(|error| spans.contains(&error.span))
                    .cloned(),
            );
        }
        let diagnostics =
            isolate_verifier_errors(&mut program, diagnostics, &self.recoverable_branch_spans);
        if diagnostics.is_empty() {
            progress(crate::CompileProgress {
                phase: crate::CompilePhase::Verify,
                completed: instruction_count as u32,
                total: instruction_count as u32,
                retained_source_bytes: 0,
                instruction_count: instruction_count as u32,
            });
            Ok(program)
        } else {
            Err(diagnostics)
        }
    }

    pub fn compile_provider(
        self,
        mut provider: impl crate::CompileSourceProvider,
        progress: &mut dyn FnMut(crate::CompileProgress),
    ) -> Result<Program, Vec<Diagnostic>> {
        crate::validate_compile_sources(provider.sources())?;
        let mut session = ResumableCompileSession::new(self, provider.sources().to_vec())?;
        loop {
            let request = session.next_source()?;
            for mut event in session.drain_progress() {
                event.retained_source_bytes = provider.retained_source_bytes();
                progress(event);
            }
            let Some(request) = request else {
                break;
            };
            let text = if request.final_pass {
                provider.read_final(request.index)
            } else {
                provider.read(request.index)
            }
            .map_err(|message| {
                vec![Diagnostic::error(
                    "E_SOURCE_READ",
                    message,
                    Span::line(session.source_id_for_request(request.index), 1, 0),
                )]
            })?;
            let retained = provider.retained_source_bytes();
            session.supply_source_with_progress(request.index, text, &mut |mut event| {
                event.retained_source_bytes = retained;
                progress(event);
            })?;
            for mut event in session.drain_progress() {
                event.retained_source_bytes = provider.retained_source_bytes();
                progress(event);
            }
        }
        let result = session.finish();
        for mut event in session.drain_progress() {
            event.retained_source_bytes = provider.retained_source_bytes();
            progress(event);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{FunctionIdIndex, ResumableCompileSession};
    use crate::{CompilePhase, CompileSourceDescriptor, Compiler, DEFAULT_COMPATIBILITY_PROFILE};

    fn function(id: u32, name: &str, source: u32, line: u32) -> crate::Function {
        crate::Function {
            id,
            name: name.into(),
            source_name: name.into(),
            entry: 0,
            end: 0,
            source,
            span: crate::Span::line(source, line, 1),
            parameters: std::sync::Arc::from([]),
            local_variables: Vec::new(),
            local_names: Vec::new(),
            temporary_variables: Vec::new(),
            labels: Vec::new(),
            return_type: None,
            event: false,
            event_priority: false,
            event_later: false,
            event_single: false,
            callable: true,
        }
    }

    #[test]
    fn unique_span_index_rejects_wrong_and_missing_names() {
        let functions = vec![function(0, "MAIN", 3, 10)];
        let index = FunctionIdIndex::new(&functions);

        assert!(index.by_full_span.is_none());
        assert_eq!(index.get(&functions, 3, 10, 1, "MAIN"), Some(0));
        assert_eq!(index.get(&functions, 3, 10, 1, "OTHER"), None);
        assert_eq!(index.get(&functions, 3, 11, 1, "MAIN"), None);
    }

    #[test]
    fn duplicate_spans_fallback_to_last_matching_name() {
        let functions = vec![
            function(0, "FIRST", 3, 10),
            function(1, "SECOND", 3, 10),
            function(2, "SECOND", 3, 10),
        ];
        let index = FunctionIdIndex::new(&functions);

        assert!(index.by_full_span.is_some());
        assert_eq!(index.get(&functions, 3, 10, 1, "FIRST"), Some(0));
        assert_eq!(index.get(&functions, 3, 10, 1, "SECOND"), Some(2));
        assert_eq!(index.get(&functions, 3, 10, 1, "MISSING"), None);
    }

    #[test]
    fn finalization_progress_is_emitted_in_phase_order_during_source_supply() {
        let source = "@SYSTEM_TITLE\nRETURN\n";
        let mut session = ResumableCompileSession::new(
            Compiler::new(DEFAULT_COMPATIBILITY_PROFILE),
            vec![CompileSourceDescriptor {
                path: "ERB/TITLE.ERB".into(),
                layer: 0,
                bytes: source.len() as u64,
            }],
        )
        .expect("compile session");

        let header = session
            .next_source()
            .expect("header request")
            .expect("header source");
        assert!(!header.final_pass);
        let mut progress = Vec::new();
        session
            .supply_source_with_progress(header.index, source.into(), &mut |event| {
                progress.push(event)
            })
            .expect("header source supply");

        let body = session
            .next_source()
            .expect("body request")
            .expect("body source");
        assert!(body.final_pass);
        session
            .supply_source_with_progress(body.index, source.into(), &mut |event| {
                progress.push(event)
            })
            .expect("final source supply");
        assert!(session.drain_progress().is_empty());

        let bodies_complete = progress
            .iter()
            .position(|event| event.phase == CompilePhase::Bodies && event.completed == event.total)
            .expect("body completion progress");
        let link_started = progress
            .iter()
            .position(|event| event.phase == CompilePhase::Link && event.completed == 0)
            .expect("link start progress");
        let link_completed = progress
            .iter()
            .position(|event| event.phase == CompilePhase::Link && event.completed == event.total)
            .expect("link completion progress");
        let verification_started = progress
            .iter()
            .position(|event| event.phase == CompilePhase::Verify && event.completed == 0)
            .expect("verification start progress");
        let verification_completed = progress
            .iter()
            .position(|event| {
                event.phase == CompilePhase::Verify
                    && event.completed == event.total
                    && event.total > 0
            })
            .expect("verification completion progress");
        assert!(bodies_complete < verification_started);
        assert!(bodies_complete < link_started);
        assert!(link_started < link_completed);
        assert!(link_completed < verification_started);
        assert!(verification_started < verification_completed);
        session.finish().expect("verified program");
    }
}
