use brera_core::{
    CompilePhase, CompileSession, CompileSourceDescriptor, CompileSourceRequest, Diagnostic,
    Program, ProgramBundle, verify_program,
};
use serde::Deserialize;

use super::{ProjectDataFile, prepare_project_with_warnings};

#[cfg(test)]
pub(crate) fn load_program(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
    cached_program: Option<&[u8]>,
) -> Result<(Program, Option<Vec<u8>>, bool), LoadProgramError> {
    load_program_inner(bundle, data_files, None, cached_program, true)
}

pub(crate) fn load_program_deferred(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
    cache_identity: Option<&str>,
    cached_program: Option<&[u8]>,
) -> Result<(Program, Option<Vec<u8>>, bool), LoadProgramError> {
    load_program_inner(bundle, data_files, cache_identity, cached_program, false)
}

fn load_program_inner(
    bundle: ProgramBundle,
    data_files: Vec<ProjectDataFile>,
    cache_identity: Option<&str>,
    cached_program: Option<&[u8]>,
    emit_artifact: bool,
) -> Result<(Program, Option<Vec<u8>>, bool), LoadProgramError> {
    let (bundle, project_diagnostics) =
        prepare_project_with_warnings(bundle, data_files).map_err(LoadProgramError::Project)?;
    if let Some(data) = cached_program {
        let expected_id = brera_core::program_bundle_id(&bundle);
        if let Ok(mut program) = decode_compile_artifact(data, cache_identity)
            && program.program_id == expected_id
            && verify_program(&program).is_empty()
            && source_metadata_matches(&program, &bundle)
        {
            program
                .diagnostics
                .retain(|diagnostic| diagnostic.code != "W_PROJECT_CSV");
            program.diagnostics.splice(0..0, project_diagnostics);
            return Ok((program, None, true));
        }
    }
    let program = compile_with_progress(bundle).map_err(|mut failure| {
        failure
            .diagnostics
            .splice(0..0, project_diagnostics.iter().cloned());
        LoadProgramError::Compile(failure)
    })?;
    let (program, artifact) =
        finish_program(program, project_diagnostics, cache_identity, emit_artifact)?;
    Ok((program, artifact, false))
}

fn source_metadata_matches(program: &Program, bundle: &ProgramBundle) -> bool {
    let config = bundle.project_config.clone().unwrap_or_default();
    let descriptors = bundle
        .sources
        .iter()
        .map(|source| CompileSourceDescriptor {
            path: source.path.clone(),
            layer: source.layer,
            bytes: source.text.len() as u64,
        })
        .collect::<Vec<_>>();
    let (order, diagnostics) = brera_core::compile_source_metadata(
        &descriptors,
        config.use_lazy_loading,
        config.runtime_flag("SortWithFilename"),
    );
    program.source_order == order
        && program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "W_SHADOWED_SOURCE_COMPANION")
            .eq(diagnostics.iter())
}

pub(crate) fn prepare_streamed_session(
    bundle: ProgramBundle,
    sources: Vec<CompileSourceDescriptor>,
    data_files: Vec<ProjectDataFile>,
) -> Result<(StreamedCompileSession, Vec<Diagnostic>), LoadProgramError> {
    if !bundle.sources.is_empty() {
        return Err(LoadProgramError::Project(
            "streamed compile bundle must not contain source text".into(),
        ));
    }
    let (bundle, project_diagnostics) =
        prepare_project_with_warnings(bundle, data_files).map_err(LoadProgramError::Project)?;
    let session = StreamedCompileSession::new(bundle, sources).map_err(|mut diagnostics| {
        diagnostics.splice(0..0, project_diagnostics.iter().cloned());
        LoadProgramError::Compile(CompileFailure {
            diagnostics,
            source_order: Vec::new(),
        })
    })?;
    Ok((session, project_diagnostics))
}

pub(crate) fn finish_streamed_session(
    session: StreamedCompileSession,
    project_diagnostics: Vec<Diagnostic>,
    cache_identity: Option<&str>,
    emit_artifact: bool,
) -> Result<(Program, Option<Vec<u8>>), LoadProgramError> {
    let source_order = session.source_order();
    let program = session.run().map_err(|mut diagnostics| {
        diagnostics.splice(0..0, project_diagnostics.iter().cloned());
        LoadProgramError::Compile(CompileFailure {
            diagnostics,
            source_order,
        })
    })?;
    finish_program(program, project_diagnostics, cache_identity, emit_artifact)
}

fn finish_program(
    mut program: Program,
    project_diagnostics: Vec<Diagnostic>,
    cache_identity: Option<&str>,
    emit_artifact: bool,
) -> Result<(Program, Option<Vec<u8>>), LoadProgramError> {
    program.diagnostics.splice(0..0, project_diagnostics);
    let artifact = emit_artifact
        .then(|| encode_compile_artifact(&program, cache_identity.unwrap_or_default()))
        .transpose()
        .map_err(|error| LoadProgramError::Encode(error.to_string()))?;
    Ok((program, artifact))
}

pub(crate) struct StreamedCompileSession {
    session: CompileSession,
}

impl StreamedCompileSession {
    pub(crate) fn new(
        bundle: ProgramBundle,
        sources: Vec<CompileSourceDescriptor>,
    ) -> Result<Self, Vec<Diagnostic>> {
        Ok(Self {
            session: CompileSession::new_with_source_descriptors(bundle, sources)?,
        })
    }

    pub(crate) fn next_source_request(
        &mut self,
    ) -> Result<Option<CompileSourceRequest>, Vec<Diagnostic>> {
        let result = self.session.next_source_request();
        for progress in self.session.drain_progress() {
            report_progress(progress);
        }
        result
    }

    pub(crate) fn source_order(&self) -> Vec<u32> {
        self.session.source_order().unwrap_or_default()
    }

    pub(crate) fn supply_source(
        &mut self,
        index: usize,
        text: &str,
    ) -> Result<(), Vec<Diagnostic>> {
        let result = self
            .session
            .supply_source_with_progress(index, text, report_progress);
        for progress in self.session.drain_progress() {
            report_progress(progress);
        }
        result
    }

    pub(crate) fn run(self) -> Result<Program, Vec<Diagnostic>> {
        self.session.run(report_progress)
    }
}

#[derive(Debug)]
pub(crate) struct CompileFailure {
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) source_order: Vec<u32>,
}

fn compile_with_progress(mut bundle: ProgramBundle) -> Result<Program, CompileFailure> {
    let sources = std::mem::take(&mut bundle.sources);
    let descriptors = sources
        .iter()
        .map(|source| CompileSourceDescriptor {
            path: source.path.clone(),
            layer: source.layer,
            bytes: source.text.len() as u64,
        })
        .collect();
    let mut session = CompileSession::new_with_source_descriptors(bundle, descriptors).map_err(
        |diagnostics| CompileFailure {
            diagnostics,
            source_order: Vec::new(),
        },
    )?;
    let source_order = session.source_order().unwrap_or_default();
    loop {
        let request = session
            .next_source_request()
            .map_err(|diagnostics| CompileFailure {
                diagnostics,
                source_order: source_order.clone(),
            })?;
        for event in session.drain_progress() {
            report_progress(event);
        }
        let Some(request) = request else {
            break;
        };
        let text = sources
            .get(request.index)
            .map(|source| source.text.as_str())
            .ok_or_else(|| CompileFailure {
                diagnostics: vec![Diagnostic::error(
                    "E_SOURCE_READ",
                    format!("source index {} is out of range", request.index),
                    brera_core::Span::line(request.index as u32, 1, 0),
                )],
                source_order: source_order.clone(),
            })?;
        session
            .supply_source_with_progress(request.index, text, report_progress)
            .map_err(|diagnostics| CompileFailure {
                diagnostics,
                source_order: source_order.clone(),
            })?;
        for event in session.drain_progress() {
            report_progress(event);
        }
    }
    session
        .run(report_progress)
        .map_err(|diagnostics| CompileFailure {
            diagnostics,
            source_order,
        })
}

fn report_progress(progress: brera_core::CompileProgress) {
    let interval = (progress.total / 25).max(1);
    if progress.completed == 0
        || progress.completed == progress.total
        || progress.completed.is_multiple_of(interval)
    {
        emit_compile_progress(
            compile_phase_name(progress.phase),
            progress.completed,
            progress.total,
            progress.retained_source_bytes,
            progress.instruction_count,
        );
    }
}

fn emit_compile_progress(
    phase: &str,
    completed: u32,
    total: u32,
    retained_source_bytes: u64,
    instruction_count: u32,
) {
    #[cfg(target_arch = "wasm32")]
    super::report_compile_progress(
        phase,
        completed,
        total,
        retained_source_bytes,
        instruction_count,
    );
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (
        phase,
        completed,
        total,
        retained_source_bytes,
        instruction_count,
    );
}

fn compile_phase_name(phase: CompilePhase) -> &'static str {
    match phase {
        CompilePhase::Discovery => "discovery",
        CompilePhase::Headers => "headers",
        CompilePhase::Bodies => "bodies",
        CompilePhase::Link => "link",
        CompilePhase::Verify => "verify",
    }
}

pub(crate) const COMPILE_ARTIFACT_VERSION: u32 = 4;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompileArtifact {
    version: u32,
    compiler_version: u32,
    cache_identity: String,
    #[serde(default)]
    instructions: usize,
    program: Program,
}

pub(crate) fn encode_artifact_part(
    program: &Program,
    cache_identity: &str,
    part: usize,
) -> Result<Vec<u8>, brera_codec::CodecError> {
    if part == 0 {
        let mut bytes = vec![0x85];
        rmp_serde::encode::write_named(&mut bytes, "version")?;
        rmp_serde::encode::write_named(&mut bytes, &COMPILE_ARTIFACT_VERSION)?;
        rmp_serde::encode::write_named(&mut bytes, "compilerVersion")?;
        rmp_serde::encode::write_named(&mut bytes, &brera_core::COMPILER_SEMANTIC_VERSION)?;
        rmp_serde::encode::write_named(&mut bytes, "cacheIdentity")?;
        rmp_serde::encode::write_named(&mut bytes, cache_identity)?;
        rmp_serde::encode::write_named(&mut bytes, "instructions")?;
        rmp_serde::encode::write_named(&mut bytes, &program.code.len())?;
        rmp_serde::encode::write_named(&mut bytes, "program")?;
        return Ok(bytes);
    }
    let part = part - 1;
    let metadata_parts = program.cache_metadata_parts();
    if part < metadata_parts {
        return Ok(program
            .encode_cache_metadata_part(part)?
            .expect("metadata part exists"));
    }
    match program.code.cache_block(part - metadata_parts) {
        Some(block) => Ok(rmp_serde::to_vec(&block)?),
        None => Ok(Vec::new()),
    }
}

pub(crate) fn encode_compile_artifact(
    program: &Program,
    cache_identity: &str,
) -> Result<Vec<u8>, brera_codec::CodecError> {
    let mut bytes = Vec::new();
    let mut index = 0;
    loop {
        let part = encode_artifact_part(program, cache_identity, index)?;
        if part.is_empty() {
            return Ok(bytes);
        }
        bytes.extend(part);
        index += 1;
    }
}

pub(crate) fn decode_compile_artifact(
    data: &[u8],
    cache_identity: Option<&str>,
) -> Result<Program, LoadProgramError> {
    let mut reader = rmp_serde::Deserializer::new(std::io::Cursor::new(data));
    let mut artifact = CompileArtifact::deserialize(&mut reader)
        .map_err(|error| LoadProgramError::Artifact(error.to_string()))?;
    if artifact.version != COMPILE_ARTIFACT_VERSION {
        return Err(LoadProgramError::Artifact(format!(
            "unsupported compile artifact version {}",
            artifact.version
        )));
    }
    if artifact.compiler_version != brera_core::COMPILER_SEMANTIC_VERSION {
        return Err(LoadProgramError::Artifact(format!(
            "unsupported compile artifact compiler version {}",
            artifact.compiler_version
        )));
    }
    if cache_identity.is_some_and(|identity| artifact.cache_identity != identity) {
        return Err(LoadProgramError::Artifact(
            "compile artifact source identity mismatch".into(),
        ));
    }
    let code = &mut artifact.program.code;
    if !code.is_empty() || artifact.instructions > brera_model::MAX_COMPILE_INSTRUCTIONS {
        return Err(LoadProgramError::Artifact(
            "invalid cached instruction count".into(),
        ));
    }
    while code.len() < artifact.instructions {
        code.read_cache_block(&mut reader, artifact.instructions)
            .map_err(|error| LoadProgramError::Artifact(error.to_string()))?;
    }
    if reader.position() != data.len() as u64 {
        return Err(LoadProgramError::Artifact("trailing cache data".into()));
    }
    Ok(artifact.program)
}

#[derive(Debug)]
pub(crate) enum LoadProgramError {
    Project(String),
    Compile(CompileFailure),
    Encode(String),
    Artifact(String),
}

impl std::fmt::Display for LoadProgramError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Project(message) | Self::Encode(message) | Self::Artifact(message) => {
                formatter.write_str(message)
            }
            Self::Compile(failure) => {
                for (index, diagnostic) in failure.diagnostics.iter().enumerate() {
                    if index > 0 {
                        formatter.write_str("\n")?;
                    }
                    write!(
                        formatter,
                        "source {}:{}:{} [{}] {}",
                        diagnostic.span.source,
                        diagnostic.span.line,
                        diagnostic.span.column,
                        diagnostic.code,
                        diagnostic.message
                    )?;
                }
                Ok(())
            }
        }
    }
}
