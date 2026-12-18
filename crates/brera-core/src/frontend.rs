use crate::{Diagnostic, ParsedFile, Parser, ProgramSource, SourceRename};
use sha2::{Digest, Sha256};

#[derive(Debug)]
#[cfg(test)]
#[allow(dead_code)]
pub(crate) struct FrontendOutput {
    pub sources: Vec<ProgramSource>,
    pub parsed: Vec<ParsedFile>,
    pub macro_names: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub skipped_functions: Vec<crate::SkippedFunction>,
}

pub(crate) struct StreamingFrontendOutput {
    pub source_metadata: crate::compiler::SourceMetadata,
    pub hir: crate::hir::HirProgram,
    pub preprocessor: crate::preprocessor::PreprocessorSession,
    pub macro_names: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub skipped_functions: Vec<crate::SkippedFunction>,
    pub source_bytes: u64,
    pub fingerprints: Vec<crate::compiler::artifact::SourceFingerprint>,
    pub source_identities: Vec<crate::SourceIdentity>,
}

pub(crate) struct StreamingBodyOutput {
    pub functions: Vec<crate::hir::HirFunction>,
    pub diagnostics: Vec<Diagnostic>,
    pub skipped_functions: Vec<crate::SkippedFunction>,
}

pub(crate) struct FrontendSession {
    sources: Vec<(usize, crate::CompileSourceDescriptor)>,
    renames: Vec<SourceRename>,
    debug_mode: bool,
    headers: Vec<ProgramSource>,
    header_identities: Vec<Option<crate::SourceIdentity>>,
    header_cursor: usize,
    source_cursor: usize,
    pending: Option<usize>,
    ignore_case: bool,
    allow_full_space: bool,
    compat_error_line: bool,
    continuation_separator: String,
    translations_enabled: bool,
    preprocessor: Option<crate::preprocessor::PreprocessorSession>,
    initialization_error: Option<Vec<Diagnostic>>,
    source_metadata: crate::compiler::SourceMetadata,
    declarations: Vec<crate::hir::HirDeclaration>,
    functions: Vec<crate::hir::HirFunction>,
    macro_names: Vec<String>,
    diagnostics: Vec<Diagnostic>,
    skipped_functions: Vec<crate::SkippedFunction>,
    fingerprints: Vec<crate::compiler::artifact::SourceFingerprint>,
    source_identities: Vec<crate::SourceIdentity>,
}

impl FrontendSession {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        sources: &[(usize, crate::CompileSourceDescriptor)],
        renames: &[SourceRename],
        debug_mode: bool,
        ignore_case: bool,
        allow_full_space: bool,
        compat_error_line: bool,
        continuation_separator: String,
        translations_enabled: bool,
    ) -> Self {
        Self {
            sources: sources.to_vec(),
            renames: renames.to_vec(),
            debug_mode,
            headers: sources
                .iter()
                .map(|(_, source)| ProgramSource {
                    path: source.path.clone(),
                    text: String::new(),
                    layer: source.layer,
                })
                .collect(),
            header_identities: vec![None; sources.len()],
            header_cursor: 0,
            source_cursor: 0,
            pending: None,
            ignore_case,
            allow_full_space,
            compat_error_line,
            continuation_separator,
            translations_enabled,
            preprocessor: None,
            initialization_error: None,
            source_metadata: crate::compiler::SourceMetadata::from_descriptors(sources),
            declarations: Vec::new(),
            functions: Vec::new(),
            macro_names: Vec::new(),
            diagnostics: Vec::new(),
            skipped_functions: Vec::new(),
            fingerprints: Vec::with_capacity(sources.len()),
            source_identities: Vec::with_capacity(sources.len()),
        }
    }

    pub(crate) fn next_source(&mut self) -> Option<usize> {
        if let Some(index) = self.pending {
            return Some(index);
        }
        if self.preprocessor.is_none() {
            while self.header_cursor < self.sources.len() {
                let index = self.header_cursor;
                self.header_cursor += 1;
                if is_header_path(&self.sources[index].1.path) {
                    self.pending = Some(index);
                    return Some(index);
                }
            }
            let preprocessor = match crate::preprocessor::PreprocessorSession::new_with_separator(
                std::mem::take(&mut self.headers),
                &self.renames,
                self.debug_mode,
                self.ignore_case,
                self.allow_full_space,
                self.continuation_separator.clone(),
            ) {
                Ok(preprocessor) => preprocessor,
                Err(diagnostics) => {
                    self.initialization_error = Some(diagnostics);
                    return None;
                }
            };
            self.macro_names = preprocessor.macro_names().to_vec();
            let mut preprocessor = preprocessor;
            self.diagnostics.extend(preprocessor.take_diagnostics());
            self.preprocessor = Some(preprocessor);
        }
        if self.source_cursor < self.sources.len() {
            let index = self.source_cursor;
            self.source_cursor += 1;
            self.pending = Some(index);
            return Some(index);
        }
        None
    }

    pub(crate) fn completed_sources(&self) -> u32 {
        self.source_cursor as u32
    }

    pub(crate) fn pending_source(&self) -> Option<usize> {
        self.pending
    }

    pub(crate) fn total_sources(&self) -> u32 {
        self.sources.len() as u32
    }

    pub(crate) fn supply_source(&mut self, text: String) -> Result<(), Vec<Diagnostic>> {
        let index = self.pending.take().ok_or_else(|| {
            vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "frontend source was supplied without a pending request",
                crate::Span::default(),
            )]
        })?;
        if self.preprocessor.is_none() {
            let Some((_, descriptor)) = self.sources.get(index) else {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_STATE",
                    "frontend source descriptor is missing",
                    crate::Span::line(index as u32, 1, 0),
                )]);
            };
            if text.len() as u64 != descriptor.bytes {
                return Err(vec![Diagnostic::error(
                    "E_SOURCE_SIZE",
                    format!(
                        "{} reports {} bytes but its descriptor declares {}",
                        descriptor.path,
                        text.len(),
                        descriptor.bytes
                    ),
                    crate::Span::line(index as u32, 1, 0),
                )]);
            }
            self.header_identities[index] = Some(crate::SourceIdentity {
                bytes: text.len() as u64,
                digest: Sha256::digest(text.as_bytes()).into(),
            });
            self.headers[index].text = text;
            return Ok(());
        }
        let (_, descriptor) = &self.sources[index];
        let source_bytes = text.len() as u64;
        if source_bytes != descriptor.bytes {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_SIZE",
                format!(
                    "{} reports {source_bytes} bytes but its descriptor declares {}",
                    descriptor.path, descriptor.bytes
                ),
                crate::Span::line(index as u32, 1, 0),
            )]);
        }
        let source_hash = xxhash_rust::xxh3::xxh3_64(text.as_bytes());
        let source_digest = Sha256::digest(text.as_bytes()).into();
        if let Some(identity) = self.header_identities[index]
            && (identity.bytes != source_bytes || identity.digest != source_digest)
        {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_CHANGED",
                format!("{} changed between compiler passes", descriptor.path),
                crate::Span::line(index as u32, 1, 0),
            )]);
        }
        let preprocessor = self.preprocessor.as_mut().expect("frontend preprocessor");
        let source = preprocessor.process(
            index as u32,
            ProgramSource {
                path: descriptor.path.clone(),
                text,
                layer: descriptor.layer,
            },
            &mut self.diagnostics,
        );
        if self
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::Severity::Error)
        {
            return Err(std::mem::take(&mut self.diagnostics));
        }
        let file = isolate_file(
            Parser.parse_headers_with_case_and_space(
                index as u32,
                &source,
                self.ignore_case,
                self.allow_full_space,
            ),
            &source,
            &mut self.diagnostics,
            &mut self.skipped_functions,
            self.compat_error_line,
            true,
            self.ignore_case,
        )?;
        let file_variable_count = file.declarations.len()
            + file
                .functions
                .iter()
                .map(|function| function.declarations.len())
                .sum::<usize>();
        if self.functions.len().saturating_add(file.functions.len()) > crate::MAX_COMPILE_FUNCTIONS
            || self.declarations.len().saturating_add(file_variable_count)
                > crate::MAX_COMPILE_VARIABLES
        {
            return Err(vec![Diagnostic::error(
                "E_COMPILE_LIMIT",
                "function or variable count exceeds the supported compile limit",
                crate::Span::default(),
            )]);
        }
        self.fingerprints
            .push(crate::compiler::artifact::SourceFingerprint {
                path: descriptor.path.clone(),
                layer: descriptor.layer,
                bytes: source_bytes,
                hash: source_hash,
            });
        self.source_identities.push(crate::SourceIdentity {
            bytes: source_bytes,
            digest: source_digest,
        });
        crate::hir::lower_file_owned_with_translation(
            file,
            &source,
            &mut self.declarations,
            &mut self.functions,
            self.translations_enabled,
        );
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Result<StreamingFrontendOutput, Vec<Diagnostic>> {
        if let Some(diagnostics) = self.initialization_error {
            return Err(diagnostics);
        }
        if self.pending.is_some() || self.next_source().is_some() {
            return Err(vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "frontend sources are incomplete",
                crate::Span::default(),
            )]);
        }
        let preprocessor = self.preprocessor.take().ok_or_else(|| {
            vec![Diagnostic::error(
                "E_SOURCE_STATE",
                "frontend preprocessor was not initialized",
                crate::Span::default(),
            )]
        })?;
        Ok(StreamingFrontendOutput {
            source_metadata: self.source_metadata,
            hir: crate::hir::HirProgram {
                declarations: self.declarations,
                functions: self.functions,
            },
            preprocessor,
            macro_names: self.macro_names,
            diagnostics: self.diagnostics,
            skipped_functions: self.skipped_functions,
            source_bytes: self.sources.iter().map(|(_, source)| source.bytes).sum(),
            fingerprints: self.fingerprints,
            source_identities: self.source_identities,
        })
    }
}

pub(crate) fn sort_sources_with_policy(sources: &mut [ProgramSource], sort_with_filename: bool) {
    sources.sort_by(|left, right| {
        left.layer
            .cmp(&right.layer)
            .then_with(|| source_kind(&left.path).cmp(&source_kind(&right.path)))
            .then_with(|| {
                if sort_with_filename {
                    compare_file_order_paths(&left.path, &right.path)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
}

pub(crate) fn compare_file_order_paths(left: &str, right: &str) -> std::cmp::Ordering {
    let left_parts = left.split(['/', '\\']).collect::<Vec<_>>();
    let right_parts = right.split(['/', '\\']).collect::<Vec<_>>();
    let mut index = 0;
    while index < left_parts.len()
        && index < right_parts.len()
        && left_parts[index].to_lowercase() == right_parts[index].to_lowercase()
    {
        if index + 1 < left_parts.len() && index + 1 < right_parts.len() {
            let order = left_parts[index].cmp(right_parts[index]);
            if !order.is_eq() {
                return order;
            }
        }
        index += 1;
    }
    if index == left_parts.len() || index == right_parts.len() {
        return left_parts
            .len()
            .cmp(&right_parts.len())
            .then_with(|| left.cmp(right));
    }
    let left_file = index == left_parts.len() - 1;
    let right_file = index == right_parts.len() - 1;
    if left_file != right_file {
        return right_file.cmp(&left_file);
    }
    left_parts[index]
        .to_lowercase()
        .cmp(&right_parts[index].to_lowercase())
        .then_with(|| left_parts[index].cmp(right_parts[index]))
}

#[cfg(test)]
pub(crate) fn parse_sources(
    sources: Vec<ProgramSource>,
    renames: &[SourceRename],
    debug_mode: bool,
) -> Result<FrontendOutput, Vec<Diagnostic>> {
    let preprocessed = crate::preprocessor::preprocess_owned_sources(
        sources,
        renames,
        debug_mode,
        true,
        true,
        " ".into(),
    )?;
    let sources = preprocessed.sources;
    let parser = Parser;
    let mut diagnostics = preprocessed.diagnostics;
    let mut parsed = Vec::with_capacity(sources.len());
    let mut skipped_functions = Vec::new();
    for (id, source) in sources.iter().enumerate() {
        parsed.push(isolate_file(
            parser.parse(id as u32, source),
            source,
            &mut diagnostics,
            &mut skipped_functions,
            false,
            false,
            true,
        )?);
    }
    Ok(FrontendOutput {
        sources,
        parsed,
        macro_names: preprocessed.macro_names,
        diagnostics,
        skipped_functions,
    })
}

pub(crate) fn lower_body_source(
    source_id: u32,
    source: &ProgramSource,
    ignore_case: bool,
    allow_full_space: bool,
    compat_error_line: bool,
    translations_enabled: bool,
) -> Result<StreamingBodyOutput, Vec<Diagnostic>> {
    let parser = Parser;
    let mut diagnostics = Vec::new();
    let mut skipped_functions = Vec::new();
    let file = isolate_file(
        parser.parse_with_case_and_space(source_id, source, ignore_case, allow_full_space),
        source,
        &mut diagnostics,
        &mut skipped_functions,
        compat_error_line,
        false,
        ignore_case,
    )?;
    let mut declarations = Vec::new();
    let mut functions = Vec::new();
    crate::hir::lower_file_owned_with_translation(
        file,
        source,
        &mut declarations,
        &mut functions,
        translations_enabled,
    );
    Ok(StreamingBodyOutput {
        functions,
        diagnostics,
        skipped_functions,
    })
}

fn isolate_file(
    mut file: ParsedFile,
    source: &ProgramSource,
    diagnostics: &mut Vec<Diagnostic>,
    skipped_functions: &mut Vec<crate::SkippedFunction>,
    compat_error_line: bool,
    headers_only: bool,
    ignore_case: bool,
) -> Result<ParsedFile, Vec<Diagnostic>> {
    let errors = file
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == crate::Severity::Error)
        .cloned()
        .collect::<Vec<_>>();
    diagnostics.extend(
        file.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::Severity::Warning)
            .cloned(),
    );
    if errors.is_empty() {
        return Ok(file);
    }
    if is_header_path(&source.path) {
        diagnostics.extend(errors);
        return Err(std::mem::take(diagnostics));
    }
    let full_width_lines = if compat_error_line {
        errors
            .iter()
            .filter(|error| error.code == "E_FULLWIDTH_SPACE")
            .map(|error| error.span.line)
            .collect::<std::collections::HashSet<_>>()
    } else {
        std::collections::HashSet::new()
    };
    let executable_lines = if full_width_lines.is_empty() {
        std::collections::HashSet::new()
    } else if headers_only {
        source
            .text
            .lines()
            .enumerate()
            .filter_map(|(index, line)| {
                let line_number = index as u32 + 1;
                (full_width_lines.contains(&line_number)
                    && crate::parser::recoverable_executable_line(line, ignore_case))
                .then_some(line_number)
            })
            .collect::<std::collections::HashSet<_>>()
    } else {
        file.functions
            .iter()
            .flat_map(|function| &function.lines)
            .filter_map(|line| {
                (full_width_lines.contains(&line.span.line)
                    && crate::parser::recoverable_executable_line(&line.text, ignore_case))
                .then_some(line.span.line)
            })
            .collect()
    };
    let mut invalid = vec![Vec::new(); file.functions.len()];
    let mut fatal = Vec::new();
    for error in errors {
        if compat_error_line
            && error.code == "E_FULLWIDTH_SPACE"
            && executable_lines.contains(&error.span.line)
            && file
                .functions
                .first()
                .is_some_and(|function| function.span.line <= error.span.line)
        {
            continue;
        }
        // Malformed labels have no function boundary to own the diagnostic.
        if error.code == "E_FUNCTION_HEADER" {
            fatal.push(error);
            continue;
        }
        if let Some(index) = file
            .functions
            .partition_point(|function| function.span.line <= error.span.line)
            .checked_sub(1)
        {
            invalid[index].push(error);
        } else {
            fatal.push(error);
        }
    }
    if !fatal.is_empty() {
        diagnostics.extend(fatal);
        return Err(std::mem::take(diagnostics));
    }
    let mut index = 0;
    file.functions.retain(|function| {
        let errors = std::mem::take(&mut invalid[index]);
        index += 1;
        if errors.is_empty() {
            return true;
        }
        diagnostics.push(skipped_warning(&function.name, function.span, &errors));
        skipped_functions.push(crate::SkippedFunction {
            name: function.name.clone(),
            source_name: function.source_name.clone(),
            span: function.span,
            diagnostics: errors,
        });
        false
    });
    Ok(file)
}

pub(crate) fn skipped_warning(name: &str, span: crate::Span, errors: &[Diagnostic]) -> Diagnostic {
    let detail = errors
        .iter()
        .map(|error| format!("{}: {}", error.code, error.message))
        .collect::<Vec<_>>()
        .join("; ");
    Diagnostic::warning(
        "W_FUNCTION_SKIPPED",
        format!("function {name} was excluded: {detail}"),
        span,
    )
}

fn source_kind(path: &str) -> u8 {
    if is_header_path(path) { 0 } else { 1 }
}

pub(crate) fn is_header_path(path: &str) -> bool {
    path.as_bytes()
        .get(path.len().saturating_sub(4)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".erh"))
}

#[cfg(test)]
mod tests {
    use crate::ProgramSource;

    #[test]
    fn fullwidth_compat_keeps_only_retained_executable_lines() {
        for headers_only in [false, true] {
            for (line, recoverable) in [
                ("PRINTL　hello", true),
                ("VARI　BAD, 2", false),
                ("VARS　BAD, 2", false),
                ("#DIM BAD　2", false),
                ("$BAD　LABEL", false),
                ("ENDIF　1", false),
                ("SELECTCASE　1", false),
                ("PRINTDATA　1", false),
                ("TRYCALLLIST　1", false),
            ] {
                let source = ProgramSource {
                    path: "TEST.ERB".into(),
                    text: format!("@TEST\n{line}\nRETURN\n"),
                    layer: 0,
                };
                let parsed = if headers_only {
                    crate::Parser.parse_headers_with_case_and_space(0, &source, true, false)
                } else {
                    crate::Parser.parse_with_case_and_space(0, &source, true, false)
                };
                let mut diagnostics = Vec::new();
                let mut skipped = Vec::new();
                let file = super::isolate_file(
                    parsed,
                    &source,
                    &mut diagnostics,
                    &mut skipped,
                    true,
                    headers_only,
                    true,
                )
                .unwrap();
                assert_eq!(
                    !file.functions.is_empty(),
                    recoverable,
                    "{line}, {headers_only}"
                );
                assert_eq!(!skipped.is_empty(), !recoverable, "{line}, {headers_only}");
                if recoverable && !headers_only {
                    assert!(
                        file.functions[0]
                            .lines
                            .iter()
                            .any(|value| value.text == line)
                    );
                }
            }
        }
    }

    #[test]
    fn orders_headers_before_bodies_within_each_layer() {
        let mut sources = vec![
            ProgramSource {
                path: "B.ERB".into(),
                text: "@B".into(),
                layer: 0,
            },
            ProgramSource {
                path: "A.ERH".into(),
                text: "#DIM A".into(),
                layer: 0,
            },
            ProgramSource {
                path: "C.ERH".into(),
                text: "#DIM C".into(),
                layer: -1,
            },
        ];
        super::sort_sources_with_policy(&mut sources, true);
        assert_eq!(
            sources
                .iter()
                .map(|source| source.path.as_str())
                .collect::<Vec<_>>(),
            ["C.ERH", "A.ERH", "B.ERB"]
        );
    }

    #[test]
    fn recognizes_header_suffix_without_normalizing_the_path() {
        assert!(super::is_header_path("한글/값.ErH"));
        assert!(!super::is_header_path("한글/값.ERB"));
        assert!(!super::is_header_path("값"));
    }

    #[test]
    fn preprocesses_before_parsing_and_preserves_source_ids() {
        let output = super::parse_sources(
            vec![
                ProgramSource {
                    path: "A.ERH".into(),
                    text: "#DEFINE VALUE 7\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "B.ERB".into(),
                    text: "@START\nPRINTVL VALUE\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("frontend");
        assert_eq!(output.parsed[1].source, 1);
        assert_eq!(output.parsed[1].functions[0].lines[0].text, "PRINTVL 7");
        assert_eq!(output.parsed[1].functions[0].lines[0].span.line, 2);
    }

    #[test]
    fn rejects_unknown_and_misplaced_directives_with_source_spans() {
        let unknown = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERB".into(),
                text: "@SYSTEM_TITLE\n#NOTREAL VALUE\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("function-local directive error is isolated");
        assert_eq!(unknown.skipped_functions.len(), 1);
        assert_eq!(
            unknown.skipped_functions[0].diagnostics[0].code,
            "E_DIRECTIVE_UNKNOWN"
        );
        assert_eq!(unknown.skipped_functions[0].diagnostics[0].span.line, 2);

        let misplaced = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERH".into(),
                text: "#FUNCTION\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect_err("misplaced directive");
        assert_eq!(misplaced[0].code, "E_DIRECTIVE_SCOPE");
        assert_eq!(misplaced[0].span.line, 1);

        let attribute = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERH".into(),
                text: "#DIM MYSTERY VALUE, nope\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect_err("unknown declaration attribute");
        assert_eq!(attribute[0].code, "E_DECLARATION_ATTRIBUTE");
        assert_eq!(attribute[0].span.line, 1);

        let dimension = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERH".into(),
                text: "#DIM VALUE, nope\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("dimension expressions are resolved by the compiler");
        assert_eq!(
            dimension.parsed[0].declarations[0].dimension_expressions,
            [Some("nope".into())]
        );
    }

    #[test]
    fn rejects_macro_directives_outside_headers_and_near_miss_names() {
        let body = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERB".into(),
                text: "@MAIN\n#DEFINE VALUE 1\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("invalid body directive is isolated");
        assert_eq!(
            body.skipped_functions[0].diagnostics[0].code,
            "E_DIRECTIVE_UNKNOWN"
        );

        let header = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERH".into(),
                text: "#DEFINED VALUE 1\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect_err("invalid header directive remains fatal");
        assert_eq!(header[0].code, "E_DIRECTIVE_UNKNOWN");
    }

    #[test]
    fn reports_malformed_headers_as_fatal_without_blaming_previous_function() {
        let diagnostics = super::parse_sources(
            vec![ProgramSource {
                path: "A.ERB".into(),
                text: "@VALID\nRETURN\n@BROKEN(\nRETURN\n@AFTER\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect_err("malformed function headers must be reported at file scope");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "E_FUNCTION_HEADER");
        assert_eq!(diagnostics[0].span.line, 3);
    }

    #[test]
    fn filename_order_breaks_case_fold_ties_with_physical_path() {
        assert!(super::compare_file_order_paths("ERB/Foo.ERB", "ERB/foo.ERB").is_lt());
        assert!(super::compare_file_order_paths("ERB/foo.ERB", "ERB/Foo.ERB").is_gt());
        assert!(super::compare_file_order_paths("ERB/Dir/a.ERB", "ERB/dir/A.ERB").is_lt());
    }

    #[test]
    fn filename_order_processes_direct_files_before_subdirectories() {
        assert!(super::compare_file_order_paths("ERB/A.ERB", "ERB/deep/INNER.ERB").is_lt());
        assert!(super::compare_file_order_paths("ERB/deep/INNER.ERB", "ERB/A.ERB").is_gt());
    }

    #[test]
    fn filename_order_keeps_case_distinct_directories_together() {
        assert!(super::compare_file_order_paths("ERB/A/z.erh", "ERB/a/a.erh").is_lt());
        assert!(super::compare_file_order_paths("ERB/a/a.erh", "ERB/A/z.erh").is_gt());
        assert!(super::compare_file_order_paths("ERB/A.erh", "ERB/a/a.erh").is_lt());
    }
}
