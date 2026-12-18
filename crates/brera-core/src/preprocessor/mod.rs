use std::{borrow::Cow, collections::HashMap};

use foldhash::{HashMap as FastHashMap, HashSet as FastHashSet};

use crate::{
    Diagnostic, PreprocessorArgument, PreprocessorControlKind, ProgramSource, SourceRename, Span,
    macro_directive, preprocessor_control, strip_comment,
};

mod form_macros;
use form_macros::{expand_form_macros_once, has_form_macro_expansion};

const MAX_MACRO_EXPANSION_BYTES: usize = 16 * 1024 * 1024;
const MAX_MACRO_EXPANSION_PASSES: usize = 100;
const MAX_PREPROCESSED_BYTES: usize = crate::MAX_COMPILE_SOURCE_BYTES as usize;

#[derive(Debug)]
pub struct PreprocessorOutput {
    pub sources: Vec<ProgramSource>,
    pub macro_names: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn preprocess_sources(
    sources: &[ProgramSource],
    renames: &[SourceRename],
    debug_mode: bool,
) -> Result<PreprocessorOutput, Vec<Diagnostic>> {
    preprocess_sources_with_config(
        sources,
        renames,
        debug_mode,
        &crate::ProjectConfig::default(),
    )
}

pub fn preprocess_sources_with_config(
    sources: &[ProgramSource],
    renames: &[SourceRename],
    debug_mode: bool,
    project_config: &crate::ProjectConfig,
) -> Result<PreprocessorOutput, Vec<Diagnostic>> {
    preprocess_owned_sources(
        sources.to_vec(),
        renames,
        debug_mode,
        project_config.runtime_flag("IgnoreCase"),
        project_config.runtime_flag("SystemAllowFullSpace"),
        configured_continuation_separator(project_config),
    )
}

pub(crate) fn configured_continuation_separator(config: &crate::ProjectConfig) -> String {
    let value = config
        .runtime_values
        .get("ReplaceContinuationBR")
        .and_then(|value| match value {
            crate::ProjectConfigValue::String(value) => Some(value.as_str()),
            crate::ProjectConfigValue::Int(_) => None,
        })
        .or_else(|| {
            crate::project_config_spec("ReplaceContinuationBR").and_then(|spec| {
                match spec.default {
                    crate::ProjectConfigDefault::String(value) => Some(value),
                    crate::ProjectConfigDefault::Int(_) => None,
                }
            })
        })
        .unwrap_or(" ");
    value.replace('"', "")
}

pub(crate) fn preprocess_owned_sources(
    sources: Vec<ProgramSource>,
    renames: &[SourceRename],
    debug_mode: bool,
    ignore_case: bool,
    allow_full_space: bool,
    continuation_separator: String,
) -> Result<PreprocessorOutput, Vec<Diagnostic>> {
    let mut diagnostics = Vec::new();
    let mut rename_budget = TextBudget::new(MAX_PREPROCESSED_BYTES);
    let mut sources = apply_renames(sources, renames, &mut rename_budget)?;
    let (mut macros, macro_names, macro_events) = collect_macros(
        &sources,
        debug_mode,
        ignore_case,
        allow_full_space,
        &continuation_separator,
        &mut diagnostics,
    );
    let mut preprocess_budget = TextBudget::new(MAX_PREPROCESSED_BYTES);
    let mut header_macros = MacroTable::empty(ignore_case);
    for (source_id, source) in sources.iter_mut().enumerate() {
        let source_id = source_id as u32;
        let macros = if crate::frontend::is_header_path(&source.path) {
            &mut header_macros
        } else {
            &mut macros
        };
        let output = preprocess_file(
            source_id,
            source,
            macros,
            &macro_events,
            PreprocessMode {
                debug_mode,
                allow_full_space,
                continuation_separator: &continuation_separator,
            },
            &mut diagnostics,
            &mut preprocess_budget,
        );
        *source = output;
    }
    if diagnostics
        .iter()
        .all(|diagnostic| diagnostic.severity == crate::Severity::Warning)
    {
        Ok(PreprocessorOutput {
            sources,
            macro_names,
            diagnostics,
        })
    } else {
        Err(diagnostics)
    }
}

struct TextBudget {
    limit: usize,
    remaining: usize,
}

impl TextBudget {
    const fn new(limit: usize) -> Self {
        Self {
            limit,
            remaining: limit,
        }
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), ()> {
        self.remaining = self.remaining.checked_sub(bytes).ok_or(())?;
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        self.remaining = self
            .remaining
            .checked_add(bytes)
            .filter(|remaining| *remaining <= self.limit)
            .expect("budget release matches reserved bytes");
    }
}

fn apply_renames(
    mut sources: Vec<ProgramSource>,
    renames: &[SourceRename],
    budget: &mut TextBudget,
) -> Result<Vec<ProgramSource>, Vec<Diagnostic>> {
    if renames.iter().any(|rename| {
        rename
            .key
            .chars()
            .chain(rename.value.chars())
            .any(|value| matches!(value, '\r' | '\n'))
    }) {
        return Err(vec![Diagnostic::error(
            "E_SOURCE_RENAME",
            "source rename keys and values cannot contain line breaks",
            Span::default(),
        )]);
    }
    let renames = renames
        .iter()
        .map(|rename| (rename.key.clone(), rename.value.clone()))
        .collect::<HashMap<_, _>>();
    for (source_id, source) in sources.iter_mut().enumerate() {
        let result = if source.text.contains("[[") {
            replace_rename_tokens(&source.text, &renames, budget.remaining)
        } else {
            Ok(std::mem::take(&mut source.text))
        };
        let Ok(text) = result.and_then(|text| {
            budget.reserve(text.len())?;
            Ok(text)
        }) else {
            return Err(vec![preprocessed_size_diagnostic(source_id as u32)]);
        };
        source.text = text;
    }
    Ok(sources)
}

fn replace_rename_tokens(
    source: &str,
    renames: &HashMap<String, String>,
    limit: usize,
) -> Result<String, ()> {
    let mut output = String::new();
    for line in source.split_inclusive(['\r', '\n']) {
        replace_rename_tokens_line(&mut output, line, renames, limit)?;
    }
    Ok(output)
}

fn replace_rename_tokens_line(
    output: &mut String,
    source: &str,
    renames: &HashMap<String, String>,
    limit: usize,
) -> Result<(), ()> {
    let mut rest = source;
    while let Some(start) = rest.find("[[") {
        append_bounded(output, &rest[..start], limit)?;
        let token = &rest[start..];
        let Some(end) = token.find("]]") else {
            append_bounded(output, token, limit)?;
            return Ok(());
        };
        let end = end + 2;
        let token = &token[..end];
        append_bounded(
            output,
            renames.get(token).map_or(token, String::as_str),
            limit,
        )?;
        rest = &rest[start + end..];
    }
    append_bounded(output, rest, limit)
}

fn append_bounded(output: &mut String, value: &str, limit: usize) -> Result<(), ()> {
    let length = output
        .len()
        .checked_add(value.len())
        .filter(|length| *length <= limit)
        .ok_or(())?;
    output.try_reserve(length - output.len()).map_err(|_| ())?;
    output.push_str(value);
    Ok(())
}

fn preprocessed_size_diagnostic(source: u32) -> Diagnostic {
    Diagnostic::error(
        "E_PREPROCESSOR_SIZE",
        format!(
            "preprocessed source exceeds {} MiB",
            MAX_PREPROCESSED_BYTES / (1024 * 1024)
        ),
        Span::line(source, 1, 0),
    )
}

#[derive(Clone, Debug)]
struct MacroDefinition {
    replacement: String,
}

pub(crate) struct MacroTable {
    definitions: FastHashMap<String, MacroDefinition>,
    misses: FastHashSet<String>,
    has_non_ascii: bool,
    ignore_case: bool,
}

#[derive(Clone)]
struct MacroEvent {
    name: String,
    replacement: String,
}

impl MacroTable {
    pub(crate) fn empty(ignore_case: bool) -> Self {
        Self {
            definitions: FastHashMap::default(),
            misses: FastHashSet::default(),
            has_non_ascii: false,
            ignore_case,
        }
    }

    fn define(&mut self, name: &str, replacement: &str) {
        self.has_non_ascii |= !name.is_ascii();
        self.misses.clear();
        let key = self.key(name);
        self.definitions.insert(
            key,
            MacroDefinition {
                replacement: replacement.to_owned(),
            },
        );
    }

    fn key(&self, name: &str) -> String {
        if self.ignore_case {
            crate::identifier::key(name)
        } else {
            name.to_owned()
        }
    }

    pub(crate) fn expand_value<'a>(
        &mut self,
        text: &'a str,
        form: bool,
        span: Span,
    ) -> Result<Cow<'a, str>, Diagnostic> {
        expand_macros_in(text, self, form).map_err(|error| match error {
            MacroExpansionError::PassLimit => Diagnostic::error(
                "E_MACRO_RECURSION",
                "macro expansion exceeded 100 passes",
                span,
            ),
            MacroExpansionError::SizeLimit => Diagnostic::error(
                "E_MACRO_EXPANSION_SIZE",
                "macro expansion exceeds 16 MiB",
                span,
            ),
            MacroExpansionError::FormScan => crate::form::form_scan_limit(span),
        })
    }
}

pub(crate) struct PreprocessorSession {
    macros: MacroTable,
    header_macros: MacroTable,
    macro_events: HashMap<(u32, u32), MacroEvent>,
    macro_names: Vec<String>,
    renames: HashMap<String, String>,
    debug_mode: bool,
    allow_full_space: bool,
    continuation_separator: String,
    diagnostics: Vec<Diagnostic>,
    rename_budget: TextBudget,
    preprocess_budget: TextBudget,
    renamed_bytes: HashMap<u32, usize>,
    preprocessed_bytes: HashMap<u32, usize>,
}

impl PreprocessorSession {
    #[cfg(test)]
    pub(crate) fn new(
        headers: &[ProgramSource],
        renames: &[SourceRename],
        debug_mode: bool,
        ignore_case: bool,
        allow_full_space: bool,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::new_with_separator(
            headers.to_vec(),
            renames,
            debug_mode,
            ignore_case,
            allow_full_space,
            " ".into(),
        )
    }

    pub(crate) fn new_with_separator(
        headers: Vec<ProgramSource>,
        renames: &[SourceRename],
        debug_mode: bool,
        ignore_case: bool,
        allow_full_space: bool,
        continuation_separator: String,
    ) -> Result<Self, Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        let mut rename_budget = TextBudget::new(MAX_PREPROCESSED_BYTES);
        let headers = apply_renames(headers, renames, &mut rename_budget)?;
        let (macros, macro_names, macro_events) = collect_macros(
            &headers,
            debug_mode,
            ignore_case,
            allow_full_space,
            &continuation_separator,
            &mut diagnostics,
        );
        if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::Severity::Error)
        {
            return Err(diagnostics);
        }
        Ok(Self {
            macros,
            header_macros: MacroTable::empty(ignore_case),
            macro_events,
            macro_names,
            renames: renames
                .iter()
                .map(|rename| (rename.key.clone(), rename.value.clone()))
                .collect(),
            debug_mode,
            allow_full_space,
            continuation_separator,
            diagnostics,
            rename_budget: TextBudget::new(MAX_PREPROCESSED_BYTES),
            preprocess_budget: TextBudget::new(MAX_PREPROCESSED_BYTES),
            renamed_bytes: HashMap::new(),
            preprocessed_bytes: HashMap::new(),
        })
    }

    pub(crate) fn macro_names(&self) -> &[String] {
        &self.macro_names
    }

    pub(crate) fn body_macros(&self) -> MacroTable {
        MacroTable {
            definitions: self.macros.definitions.clone(),
            has_non_ascii: self.macros.has_non_ascii,
            ..MacroTable::empty(self.macros.ignore_case)
        }
    }

    pub(crate) fn take_diagnostics(&mut self) -> Vec<Diagnostic> {
        std::mem::take(&mut self.diagnostics)
    }

    pub(crate) fn reset_header_macros(&mut self) {
        self.header_macros = MacroTable::empty(self.header_macros.ignore_case);
    }

    pub(crate) fn process(
        &mut self,
        source_id: u32,
        mut source: ProgramSource,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ProgramSource {
        if let Some(bytes) = self.renamed_bytes.remove(&source_id) {
            self.rename_budget.release(bytes);
        }
        if source.text.contains("[[") {
            match replace_rename_tokens(&source.text, &self.renames, self.rename_budget.remaining) {
                Ok(text) if self.rename_budget.reserve(text.len()).is_ok() => {
                    self.renamed_bytes.insert(source_id, text.len());
                    source.text = text;
                }
                _ => {
                    diagnostics.push(preprocessed_size_diagnostic(source_id));
                    source.text.clear();
                }
            }
        } else if self.rename_budget.reserve(source.text.len()).is_err() {
            diagnostics.push(preprocessed_size_diagnostic(source_id));
            source.text.clear();
        } else {
            self.renamed_bytes.insert(source_id, source.text.len());
        }
        if let Some(bytes) = self.preprocessed_bytes.remove(&source_id) {
            self.preprocess_budget.release(bytes);
        }
        let header = crate::frontend::is_header_path(&source.path);
        let macros = if header {
            &mut self.header_macros
        } else {
            &mut self.macros
        };
        let output = preprocess_file(
            source_id,
            &source,
            macros,
            &self.macro_events,
            PreprocessMode {
                debug_mode: self.debug_mode,
                allow_full_space: self.allow_full_space,
                continuation_separator: &self.continuation_separator,
            },
            diagnostics,
            &mut self.preprocess_budget,
        );
        drop(source);
        self.preprocessed_bytes.insert(source_id, output.text.len());
        output
    }
}

impl MacroTable {
    fn contains(&mut self, name: &str) -> bool {
        self.resolve(name)
    }

    fn resolve(&mut self, name: &str) -> bool {
        if self.definitions.contains_key(name) {
            return true;
        }
        if !self.ignore_case {
            return false;
        }
        if name.is_ascii() {
            if !name.bytes().any(|value| value.is_ascii_lowercase()) {
                return false;
            }
        } else if !self.has_non_ascii {
            return false;
        }
        if self.misses.contains(name) {
            return false;
        }
        let key = self.key(name);
        if self.definitions.contains_key(&key) {
            let replacement = self.definitions[&key].replacement.clone();
            self.definitions
                .insert(name.to_owned(), MacroDefinition { replacement });
            true
        } else {
            self.misses.insert(name.to_owned());
            false
        }
    }

    fn replacement(&self, name: &str) -> Option<&str> {
        self.definitions
            .get(name)
            .map(|definition| definition.replacement.as_str())
    }
}

fn collect_macros(
    sources: &[ProgramSource],
    debug_mode: bool,
    ignore_case: bool,
    allow_full_space: bool,
    continuation_separator: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> (MacroTable, Vec<String>, HashMap<(u32, u32), MacroEvent>) {
    let mut macros = MacroTable::empty(ignore_case);
    let mut names = Vec::new();
    let mut events = HashMap::new();
    for (source_id, source) in sources
        .iter()
        .enumerate()
        .filter(|(_, source)| crate::frontend::is_header_path(&source.path))
    {
        let text = normalize_newlines(&source.text);
        let mut state = ConditionalState::default();
        let lines: Vec<_> = text.lines().collect();
        let next_closing = continuation_closings(&lines);
        let mut cursor = 0;
        while cursor < lines.len() {
            let line = cursor;
            let mut raw = lines[cursor].to_owned();
            if state.active()
                && state.skip_depth == 0
                && let Ok(Some((joined, end, _))) = assemble_continuation(
                    &lines,
                    &next_closing,
                    cursor,
                    continuation_separator,
                    debug_mode,
                )
            {
                raw = joined;
                cursor = end;
            }
            cursor += 1;
            let raw = raw.as_str();
            let trimmed = trim_source_start(raw, allow_full_space);
            let forced = trimmed
                .strip_prefix(";!;")
                .or_else(|| trimmed.strip_prefix(";^;"));
            let debug_only = forced
                .is_none()
                .then(|| trimmed.strip_prefix(";#;"))
                .flatten();
            if debug_only.is_some() && !debug_mode {
                continue;
            }
            let effective = forced.or(debug_only).unwrap_or(raw);
            let control_text = trim_source(strip_comment(effective), allow_full_space);
            if let Some((control, argument)) =
                control_line(control_text, ignore_case, allow_full_space)
            {
                let invalid_argument = match control.argument {
                    PreprocessorArgument::None => !argument.is_empty(),
                    PreprocessorArgument::MacroName => argument.is_empty(),
                };
                if invalid_argument {
                    continue;
                }
                let _ = state.apply(
                    control,
                    argument,
                    &mut macros,
                    debug_mode,
                    Span::line(source_id as u32, line as u32 + 1, raw.len()),
                );
                continue;
            }
            if !state.active() || state.skip_depth != 0 {
                continue;
            }
            let clean = trim_source(strip_comment(effective), allow_full_space);
            let Some((directive, rest)) = hash_directive(clean, allow_full_space) else {
                continue;
            };
            if configured_macro_directive(directive, ignore_case).is_none() {
                continue;
            }
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            let token = parts.next().unwrap_or_default().trim();
            let (name, function_like) = token
                .split_once('(')
                .map_or((token, false), |(name, _)| (name, true));
            if !valid_macro_name(name) {
                diagnostics.push(Diagnostic::error(
                    "E_MACRO_NAME",
                    "#DEFINE requires a valid macro name",
                    Span::line(source_id as u32, line as u32 + 1, raw.len()),
                ));
                continue;
            }
            if function_like {
                diagnostics.push(Diagnostic::error(
                    "E_MACRO_FUNCTION_UNSUPPORTED",
                    "function-like macros cannot be declared in the EmuEE profile",
                    Span::line(source_id as u32, line as u32 + 1, raw.len()),
                ));
                continue;
            }
            let display_name = name;
            let name = if ignore_case {
                crate::identifier::key(display_name)
            } else {
                display_name.to_owned()
            };
            let span = Span::line(source_id as u32, line as u32 + 1, raw.len());
            let replacement = parts.next().unwrap_or_default().trim().to_owned();
            if macros
                .definitions
                .get(&name)
                .is_some_and(|definition: &MacroDefinition| definition.replacement == replacement)
            {
                diagnostics.push(Diagnostic::warning(
                    "W_MACRO_DUPLICATE_IDENTICAL",
                    format!("macro {name} repeats an identical definition"),
                    span,
                ));
                continue;
            }
            let conflict = if macros.definitions.contains_key(&name) {
                Some((
                    "E_MACRO_DUPLICATE",
                    format!("macro {name} is already defined"),
                ))
            } else if reserved_macro_name(&name) {
                Some((
                    "E_MACRO_RESERVED_NAME",
                    format!("macro {name} conflicts with an EmuEE reserved name"),
                ))
            } else if (ignore_case || name == crate::identifier::key(&name))
                && crate::builtin(&name).is_some()
            {
                Some((
                    "E_MACRO_BUILTIN_NAME",
                    format!("macro {name} conflicts with a builtin name"),
                ))
            } else if (ignore_case || name == crate::identifier::key(&name))
                && crate::variable(&name).is_some()
            {
                Some((
                    "E_MACRO_VARIABLE_NAME",
                    format!("macro {name} conflicts with a system variable name"),
                ))
            } else {
                None
            };
            if let Some((code, message)) = conflict {
                diagnostics.push(Diagnostic::error(code, message, span));
                continue;
            }
            names.push(display_name.to_owned());
            events.insert(
                (source_id as u32, line as u32 + 1),
                MacroEvent {
                    name: display_name.to_owned(),
                    replacement: replacement.clone(),
                },
            );
            macros.define(&name, &replacement);
        }
    }
    (macros, names, events)
}

#[derive(Clone, Copy)]
struct Conditional {
    parent_active: bool,
    branch_active: bool,
    matched: bool,
    in_else: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BlockKind {
    Conditional,
    Skip,
}

#[derive(Default)]
struct ConditionalState {
    skip_depth: u32,
    conditionals: Vec<Conditional>,
    blocks: Vec<BlockKind>,
}

impl ConditionalState {
    fn active(&self) -> bool {
        self.conditionals
            .last()
            .is_none_or(|frame| frame.parent_active && frame.branch_active)
    }

    fn apply(
        &mut self,
        control: &crate::PreprocessorControlSpec,
        argument: &str,
        macros: &mut MacroTable,
        debug_mode: bool,
        span: Span,
    ) -> Option<Diagnostic> {
        let active = self.active();
        match control.kind {
            PreprocessorControlKind::SkipStart => {
                if self.skip_depth != 0 {
                    return Some(Diagnostic::warning(
                        "W_PP_SKIP_NESTED",
                        "[SKIPSTART] cannot be nested",
                        span,
                    ));
                }
                self.skip_depth = 1;
                self.blocks.push(BlockKind::Skip);
            }
            PreprocessorControlKind::SkipEnd => {
                if self.blocks.last() != Some(&BlockKind::Skip) {
                    return Some(Diagnostic::warning(
                        "W_PP_SKIPEND",
                        "[SKIPEND] has no matching [SKIPSTART]",
                        span,
                    ));
                }
                self.blocks.pop();
                self.skip_depth = 0;
            }
            PreprocessorControlKind::MacroConditional
            | PreprocessorControlKind::DebugConditional
            | PreprocessorControlKind::ReleaseConditional => {
                let condition = match control.kind {
                    PreprocessorControlKind::MacroConditional => macros.contains(argument),
                    PreprocessorControlKind::DebugConditional => debug_mode,
                    PreprocessorControlKind::ReleaseConditional => !debug_mode,
                    _ => unreachable!(),
                };
                self.conditionals.push(Conditional {
                    parent_active: active,
                    branch_active: condition,
                    matched: condition,
                    in_else: false,
                });
                self.blocks.push(BlockKind::Conditional);
            }
            PreprocessorControlKind::MacroElseIf => {
                if self.blocks.last() != Some(&BlockKind::Conditional) {
                    return Some(Diagnostic::error(
                        "E_PP_ELSEIF",
                        "[ELSEIF] has no matching [IF]",
                        span,
                    ));
                }
                let frame = self
                    .conditionals
                    .last_mut()
                    .expect("conditional block has a frame");
                if frame.in_else {
                    return Some(Diagnostic::error(
                        "E_PP_ELSEIF_AFTER_ELSE",
                        "[ELSEIF] cannot follow [ELSE]",
                        span,
                    ));
                }
                let condition = macros.contains(argument);
                frame.branch_active = !frame.matched && condition;
                frame.matched |= condition;
            }
            PreprocessorControlKind::ConditionalElse => {
                if self.blocks.last() != Some(&BlockKind::Conditional) {
                    return Some(Diagnostic::error(
                        "E_PP_ELSE",
                        "[ELSE] has no matching [IF]",
                        span,
                    ));
                }
                let frame = self
                    .conditionals
                    .last_mut()
                    .expect("conditional block has a frame");
                if frame.in_else {
                    let diagnostic = Diagnostic::error(
                        "E_PP_ELSE_DUPLICATE",
                        "conditional block has more than one [ELSE]",
                        span,
                    );
                    frame.branch_active = !frame.matched;
                    frame.matched = true;
                    frame.in_else = true;
                    return Some(diagnostic);
                }
                frame.branch_active = !frame.matched;
                frame.matched = true;
                frame.in_else = true;
            }
            PreprocessorControlKind::ConditionalEnd => {
                if self.blocks.last() != Some(&BlockKind::Conditional) {
                    return Some(Diagnostic::error(
                        "E_PP_ENDIF",
                        "[ENDIF] has no matching [IF]",
                        span,
                    ));
                }
                self.blocks.pop();
                self.conditionals.pop();
            }
        }
        None
    }
}

struct PreprocessMode<'a> {
    debug_mode: bool,
    allow_full_space: bool,
    continuation_separator: &'a str,
}

fn preprocess_file(
    source: u32,
    file: &ProgramSource,
    macros: &mut MacroTable,
    macro_events: &HashMap<(u32, u32), MacroEvent>,
    mode: PreprocessMode<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut TextBudget,
) -> ProgramSource {
    let PreprocessMode {
        debug_mode,
        allow_full_space,
        continuation_separator,
    } = mode;
    let ignore_case = macros.ignore_case;
    if file.text.len() > budget.remaining {
        diagnostics.push(preprocessed_size_diagnostic(source));
        return ProgramSource {
            path: file.path.clone(),
            text: String::new(),
            layer: file.layer,
        };
    }
    let normalized = normalize_newlines(&file.text);
    let limit = budget.remaining;
    let mut output = String::new();
    if output.try_reserve(normalized.len()).is_err() {
        diagnostics.push(preprocessed_size_diagnostic(source));
        return ProgramSource {
            path: file.path.clone(),
            text: String::new(),
            layer: file.layer,
        };
    }
    macro_rules! append {
        ($value:expr) => {
            if append_bounded(&mut output, $value, limit).is_err() {
                diagnostics.push(preprocessed_size_diagnostic(source));
                return ProgramSource {
                    path: file.path.clone(),
                    text: String::new(),
                    layer: file.layer,
                };
            }
        };
    }
    let mut state = ConditionalState::default();
    let lines: Vec<_> = normalized.lines().collect();
    let next_closing = continuation_closings(&lines);
    let mut index = 0;
    while index < lines.len() {
        let start = index;
        let mut raw = lines[index].to_owned();
        let mut consumed = 0;
        let mut bare = false;
        if state.active() && state.skip_depth == 0 {
            match assemble_continuation(
                &lines,
                &next_closing,
                index,
                continuation_separator,
                debug_mode,
            ) {
                Ok(Some((joined, end, is_bare))) => {
                    raw = joined;
                    bare = is_bare;
                    consumed = end - index;
                    index = end;
                }
                Ok(None) => {}
                Err(line) => {
                    diagnostics.push(Diagnostic::error(
                        "E_PP_CONTINUATION_NESTED",
                        "continuation blocks cannot be nested",
                        Span::line(source, line as u32 + 1, 0),
                    ));
                    return ProgramSource {
                        path: file.path.clone(),
                        text: String::new(),
                        layer: file.layer,
                    };
                }
            }
        }
        index += 1;
        if bare && consumed > 1 {
            append!("\n");
            consumed -= 1;
        }
        let raw = raw.as_str();
        let trimmed = trim_source_start(raw, allow_full_space);
        let forced = trimmed
            .strip_prefix(";!;")
            .or_else(|| trimmed.strip_prefix(";^;"));
        let debug_only = forced
            .is_none()
            .then(|| trimmed.strip_prefix(";#;"))
            .flatten();
        let effective = forced.or(debug_only).unwrap_or(raw);
        let line = trim_source(effective, allow_full_space);
        let control_text = trim_source(strip_comment(effective), allow_full_space);
        let span = Span::line(
            source,
            (start + usize::from(bare && index > start + 2)) as u32 + 1,
            raw.len(),
        );
        if debug_only.is_some() && !debug_mode {
            append!("\n");
            for _ in 0..consumed {
                append!("\n");
            }
            continue;
        }
        if let Some((control, argument)) = control_line(control_text, ignore_case, allow_full_space)
        {
            let invalid_argument = match control.argument {
                PreprocessorArgument::None => !argument.is_empty(),
                PreprocessorArgument::MacroName => argument.is_empty(),
            };
            if invalid_argument {
                diagnostics.push(Diagnostic::error(
                    "E_PP_ARGUMENT",
                    format!("[{}] has an invalid argument", control.name),
                    span,
                ));
                append!("\n");
                for _ in 0..consumed {
                    append!("\n");
                }
                continue;
            }
            if let Some(diagnostic) = state.apply(control, argument, macros, debug_mode, span) {
                diagnostics.push(diagnostic);
            }
            append!("\n");
            for _ in 0..consumed {
                append!("\n");
            }
            continue;
        }
        if control_text.starts_with('[') && control_text.ends_with(']') {
            let inner = &control_text[1..control_text.len() - 1].trim();
            if inner.get(..2).is_some_and(|head| {
                if ignore_case {
                    head.eq_ignore_ascii_case("IF")
                } else {
                    head == "IF"
                }
            }) {
                diagnostics.push(Diagnostic::error(
                    "E_PP_CONTROL_UNKNOWN",
                    format!("unknown preprocessor control [{inner}]"),
                    span,
                ));
                append!("\n");
                for _ in 0..consumed {
                    append!("\n");
                }
                continue;
            }
        }
        let include = state.active() && state.skip_depth == 0;
        let macro_definition = hash_directive(line, allow_full_space)
            .is_some_and(|(name, _)| configured_macro_directive(name, ignore_case).is_some());
        if include && !(macro_definition && crate::frontend::is_header_path(&file.path)) {
            match expand_source_line(effective, macros) {
                Ok(line) => append!(&line),
                Err(MacroExpansionError::PassLimit) => diagnostics.push(Diagnostic::error(
                    "E_MACRO_RECURSION",
                    "macro expansion exceeded 100 passes",
                    span,
                )),
                Err(MacroExpansionError::SizeLimit) => diagnostics.push(Diagnostic::error(
                    "E_MACRO_EXPANSION_SIZE",
                    "macro expansion exceeds 16 MiB",
                    span,
                )),
                Err(MacroExpansionError::FormScan) => {
                    diagnostics.push(crate::form::form_scan_limit(span))
                }
            }
        }
        if include
            && macro_definition
            && crate::frontend::is_header_path(&file.path)
            && let Some(event) = macro_events.get(&(source, start as u32 + 1))
        {
            macros.define(&event.name, &event.replacement);
        }
        append!("\n");
        for _ in 0..consumed {
            append!("\n");
        }
    }
    if state.skip_depth != 0 {
        diagnostics.push(Diagnostic::error(
            "E_PP_SKIP_UNCLOSED",
            "[SKIPSTART] block is not closed",
            Span::line(source, normalized.lines().count() as u32, 0),
        ));
    }
    if !state.conditionals.is_empty() {
        diagnostics.push(Diagnostic::error(
            "E_PP_IF_UNCLOSED",
            "conditional preprocessor block is not closed",
            Span::line(source, normalized.lines().count() as u32, 0),
        ));
    }
    let mut text = output;
    if budget.reserve(text.len()).is_err() {
        diagnostics.push(preprocessed_size_diagnostic(source));
        text.clear();
    }
    ProgramSource {
        path: file.path.clone(),
        text,
        layer: file.layer,
    }
}

fn expand_source_line<'a>(
    line: &'a str,
    macros: &mut MacroTable,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    let code = strip_comment(line);
    let expanded = expand_source_code(code, macros)?;
    if preserves_literal_print_semicolons(&expanded) {
        let expanded = expand_source_code(line, macros)?;
        Ok(Cow::Owned(
            crate::lexer::strip_line_comment(&expanded).to_owned(),
        ))
    } else {
        Ok(expanded)
    }
}

fn expand_source_code<'a>(
    line: &'a str,
    macros: &mut MacroTable,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    let Some((start, end)) = leading_identifier(line) else {
        return expand_macros(line, macros);
    };
    let first = &line[start..end];
    let command = first.to_uppercase();
    let print = crate::commands::print::standard(&command);
    let literal = print
        .is_some_and(|spec| spec.argument == crate::commands::print::PrintArgument::Literal)
        || matches!(command.as_str(), "DATA" | "CUSTOMDRAWLINE" | "DRAWLINE");
    if literal {
        return Ok(Cow::Borrowed(line));
    }
    let formed_target = matches!(
        crate::commands::flow::parse(&command, ""),
        Some(
            crate::commands::flow::FlowCommand::Call(crate::commands::flow::CallSpec {
                dynamic: true,
                ..
            }) | crate::commands::flow::FlowCommand::Goto(crate::commands::flow::GotoSpec {
                dynamic: true,
                ..
            }) | crate::commands::flow::FlowCommand::TryListItem
        )
    );
    let formed_input = matches!(
        crate::commands::input::parse(&command),
        Some(
            crate::commands::input::InputSpec::Input { string: true, .. }
                | crate::commands::input::InputSpec::TimedInput { string: true, .. }
        )
    );
    if formed_target || formed_input {
        let tail = &line[end..];
        if formed_input && tail.trim_start().starts_with('"') {
            return expand_macros(line, macros);
        }
        if matches!(
            crate::commands::input::parse(&command),
            Some(crate::commands::input::InputSpec::TimedInput { string: true, .. })
        ) {
            return expand_timed_input_source(line, end, tail, macros);
        }
        let split = if formed_target {
            crate::argument::form_separator(tail, &['(', '[', ','])
        } else {
            crate::argument::first_form_separator(tail)
        };
        return expand_mixed_source(line, end, end + split.unwrap_or(tail.len()), macros);
    }
    let form = crate::form::command_uses_form(&command);
    if form {
        let tail = expand_macros_in(&line[end..], macros, true)?;
        return Ok(match tail {
            Cow::Borrowed(_) => Cow::Borrowed(line),
            Cow::Owned(tail) => Cow::Owned(format!("{}{tail}", &line[..end])),
        });
    }
    let assignment = if command == "SET" {
        crate::hir::split_assignment(&line[end..])
    } else {
        crate::hir::split_assignment(line)
    };
    if let Some((_, value, _)) = assignment {
        // RHS expansion needs the resolved target type.
        let rhs = line.len() - value.len();
        let head = expand_macros(&line[..rhs], macros)?;
        return Ok(match head {
            Cow::Borrowed(_) => Cow::Borrowed(line),
            Cow::Owned(head) => Cow::Owned(format!("{head}{value}")),
        });
    }
    if !macros.resolve(first) {
        return expand_macros(line, macros);
    }
    let tail = expand_macros(&line[end..], macros)?;
    let limit = line
        .len()
        .checked_add(MAX_MACRO_EXPANSION_BYTES)
        .ok_or(MacroExpansionError::SizeLimit)?;
    let mut output = String::new();
    output
        .try_reserve(line.len())
        .map_err(|_| MacroExpansionError::SizeLimit)?;
    push_macro_expansion(&mut output, &line[..end], limit)?;
    push_macro_expansion(&mut output, &tail, limit)?;
    Ok(Cow::Owned(output))
}

fn expand_mixed_source<'a>(
    line: &'a str,
    start: usize,
    split: usize,
    macros: &mut MacroTable,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    let form = expand_macros_in(&line[start..split], macros, true)?;
    let expressions = expand_macros(&line[split..], macros)?;
    if matches!(form, Cow::Borrowed(_)) && matches!(expressions, Cow::Borrowed(_)) {
        return Ok(Cow::Borrowed(line));
    }
    let limit = line
        .len()
        .checked_add(MAX_MACRO_EXPANSION_BYTES)
        .ok_or(MacroExpansionError::SizeLimit)?;
    let mut output = String::new();
    push_macro_expansion(&mut output, &line[..start], limit)?;
    push_macro_expansion(&mut output, &form, limit)?;
    push_macro_expansion(&mut output, &expressions, limit)?;
    Ok(Cow::Owned(output))
}

fn expand_timed_input_source<'a>(
    line: &'a str,
    start: usize,
    tail: &str,
    macros: &mut MacroTable,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    let Some(timeout_end) = crate::argument::first_separator(tail) else {
        return expand_macros(line, macros);
    };
    let default_start = timeout_end + 1;
    let default_end = crate::argument::first_form_separator(&tail[default_start..])
        .map_or(tail.len(), |offset| default_start + offset);
    let timeout = expand_macros(&tail[..timeout_end], macros)?;
    let default_source = &tail[default_start..default_end];
    let default = if default_source.trim_start().starts_with('"') {
        expand_macros(default_source, macros)?
    } else {
        expand_macros_in(default_source, macros, true)?
    };
    let rest = expand_macros(&tail[default_end..], macros)?;
    if matches!(timeout, Cow::Borrowed(_))
        && matches!(default, Cow::Borrowed(_))
        && matches!(rest, Cow::Borrowed(_))
    {
        return Ok(Cow::Borrowed(line));
    }
    let limit = line
        .len()
        .checked_add(MAX_MACRO_EXPANSION_BYTES)
        .ok_or(MacroExpansionError::SizeLimit)?;
    let mut output = String::new();
    output
        .try_reserve(line.len())
        .map_err(|_| MacroExpansionError::SizeLimit)?;
    push_macro_expansion(&mut output, &line[..start], limit)?;
    push_macro_expansion(&mut output, &timeout, limit)?;
    push_macro_expansion(&mut output, &tail[timeout_end..default_start], limit)?;
    push_macro_expansion(&mut output, &default, limit)?;
    push_macro_expansion(&mut output, &rest, limit)?;
    Ok(Cow::Owned(output))
}

fn leading_identifier(line: &str) -> Option<(usize, usize)> {
    let start = line.len() - line.trim_start().len();
    let first = line[start..].chars().next()?;
    if !identifier_start(first) {
        return None;
    }
    let mut end = start + first.len_utf8();
    while let Some(next) = line[end..].chars().next() {
        if !identifier_part(next) {
            break;
        }
        end += next.len_utf8();
    }
    Some((start, end))
}

fn preserves_literal_print_semicolons(line: &str) -> bool {
    let trimmed = line.trim_start();
    let split = trimmed
        .char_indices()
        .find(|(_, value)| value.is_whitespace() || *value == '　')
        .map(|(index, _)| index)
        .unwrap_or(trimmed.len());
    let command = trimmed[..split].to_uppercase();
    let payload = trimmed[split..].trim_start();
    crate::commands::print::standard(&command).is_some_and(|spec| {
        matches!(
            spec.argument,
            crate::commands::print::PrintArgument::Literal
                | crate::commands::print::PrintArgument::Form
        ) && !payload.starts_with(['"', '\''])
            && !payload.starts_with("@\"")
            && !payload.starts_with("@'")
    })
}

fn normalize_newlines(source: &str) -> Cow<'_, str> {
    if !source.contains('\r') {
        return Cow::Borrowed(source);
    }
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(index) = rest.find('\r') {
        output.push_str(&rest[..index]);
        output.push('\n');
        rest = &rest[index + 1..];
        if let Some(next) = rest.strip_prefix('\n') {
            rest = next;
        }
    }
    output.push_str(rest);
    Cow::Owned(output)
}

fn control_line(
    line: &str,
    ignore_case: bool,
    allow_full_space: bool,
) -> Option<(&'static crate::PreprocessorControlSpec, &str)> {
    let inner = trim_source(line.strip_prefix('[')?.strip_suffix(']')?, allow_full_space);
    let split = inner
        .find(|value: char| source_whitespace(value, allow_full_space))
        .unwrap_or(inner.len());
    let (name, argument) = inner.split_at(split);
    if !ignore_case && name != name.to_uppercase() {
        return None;
    }
    preprocessor_control(name).map(|spec| (spec, argument.trim()))
}

fn configured_macro_directive(
    name: &str,
    ignore_case: bool,
) -> Option<&'static crate::MacroDirectiveSpec> {
    if !ignore_case && name != name.to_uppercase() {
        return None;
    }
    macro_directive(name)
}

fn hash_directive(line: &str, allow_full_space: bool) -> Option<(&str, &str)> {
    let inner = trim_source_start(line.strip_prefix('#')?, allow_full_space);
    let split = inner
        .find(|value: char| source_whitespace(value, allow_full_space))
        .unwrap_or(inner.len());
    let (name, argument) = inner.split_at(split);
    (!name.is_empty()).then_some((name, argument.trim()))
}

fn source_whitespace(value: char, allow_full_space: bool) -> bool {
    value.is_whitespace() && (value != '　' || allow_full_space)
}

fn trim_source_start(value: &str, allow_full_space: bool) -> &str {
    if allow_full_space {
        value.trim_start()
    } else {
        value.trim_start_matches([' ', '\t'])
    }
}

fn trim_source(value: &str, allow_full_space: bool) -> &str {
    trim_source_start(value, allow_full_space).trim_end()
}

fn valid_macro_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(identifier_start) && chars.all(identifier_part)
}

fn reserved_macro_name(name: &str) -> bool {
    matches!(
        name,
        "IS" | "TO"
            | "INT"
            | "STR"
            | "REFFUNC"
            | "STATIC"
            | "DYNAMIC"
            | "GLOBAL"
            | "PRIVATE"
            | "SAVEDATA"
            | "CHARADATA"
            | "REF"
            | "__DEBUG__"
            | "__SKIP__"
            | "_"
    )
}

fn continuation_closings(lines: &[&str]) -> Vec<Option<usize>> {
    let mut result = vec![None; lines.len()];
    let mut closing = None;
    for (index, line) in lines.iter().enumerate().rev() {
        result[index] = closing;
        if strip_comment(line).trim() == "}" {
            closing = Some(index);
        }
    }
    result
}

fn stable_continuation_form_end(
    text: &str,
    start: usize,
    limit: usize,
    depth: usize,
) -> Option<(usize, bool)> {
    if depth == 32 {
        return None;
    }
    let mut cursor = start + 2;
    while cursor < limit {
        let ch = text[cursor..].chars().next()?;
        cursor += ch.len_utf8();
        match ch {
            '"' => return Some((cursor, false)),
            '\\' => {
                let escaped = text[cursor..].chars().next()?;
                if escaped == '@' {
                    let end = crate::form::form_ternary_end(text, cursor - 1)?;
                    let body = text.get(cursor + 1..end.checked_sub(2)?)?;
                    if end < limit
                        && text[end..].starts_with('"')
                        && !body.contains(['"', '\\', '%', '{'])
                        && !text[end + 1..].contains(['"', '\\'])
                    {
                        return Some((end + 1, true));
                    }
                    return None;
                }
                cursor += escaped.len_utf8();
            }
            '%' | '{' => {
                let close = if ch == '%' { '%' } else { '}' };
                let end = crate::form::form_expression_end(text, cursor, close)?;
                if end >= limit || !stable_continuation_expression(text, cursor, end, depth) {
                    return None;
                }
                cursor = end + 1;
            }
            _ => {}
        }
    }
    None
}

fn stable_continuation_expression(text: &str, mut cursor: usize, end: usize, depth: usize) -> bool {
    let mut quote = None;
    let mut escaped = false;
    while cursor < end {
        let rest = &text[cursor..end];
        if quote.is_none() {
            if rest.starts_with("\\@") || rest.starts_with("@'") {
                return false;
            }
            if rest.starts_with("@\"") {
                let Some((next, false)) =
                    stable_continuation_form_end(text, cursor, end, depth + 1)
                else {
                    return false;
                };
                cursor = next;
                continue;
            }
        }
        let ch = rest.chars().next().expect("source character");
        cursor += ch.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        }
    }
    true
}

#[derive(Clone, Copy)]
enum ComplexContinuationTail {
    Comment,
    Retain,
    Prior(usize),
}

fn benign_continuation_text(text: &str) -> bool {
    text.chars().all(|ch| {
        ch.is_alphanumeric() || (ch.is_whitespace() && !matches!(ch, '\r' | '\n')) || ch == ';'
    })
}

fn complex_continuation_tail(
    joined: &str,
    delimiter: &str,
    literal_semicolons: bool,
) -> Option<ComplexContinuationTail> {
    let tail = joined.rsplit_once("\\@").map_or(joined, |(_, tail)| tail);
    if !tail.contains(['"', '\'', ')', ']', '}'])
        || !benign_continuation_text(delimiter)
        || delimiter.contains(';')
    {
        return None;
    }
    let prefix = if literal_semicolons {
        joined.replace(';', " ")
    } else {
        joined.to_owned()
    };
    let mut probe = prefix;
    probe.push_str(delimiter);
    let offset = probe.len();
    probe.push(';');
    let bare = strip_comment(&probe).len();
    probe.pop();
    probe.push_str("A;");
    let after_text = strip_comment(&probe).len();
    if bare < offset && after_text == bare {
        Some(ComplexContinuationTail::Prior(bare))
    } else if bare == offset && after_text == offset + 1 {
        Some(ComplexContinuationTail::Comment)
    } else if bare == offset + 1 && after_text == offset + 2 {
        Some(ComplexContinuationTail::Retain)
    } else {
        None
    }
}

#[derive(Clone, Default)]
struct ContinuationCommentState {
    quote: Option<char>,
    escaped: bool,
    after_at: bool,
    form_quote: bool,
    pending_single: bool,
    pending_form: bool,
    comment: Option<usize>,
    complex: bool,
}

impl ContinuationCommentState {
    fn scan(&mut self, text: &str, start: usize, end: usize, stop_at_comment: bool) {
        if self.complex {
            return;
        }
        if self.pending_single && text[start..end].contains('\'') {
            self.complex = true;
            return;
        }
        if self.pending_form && text[start..end].contains(['"', '\\']) {
            self.complex = true;
            return;
        }
        let mut index = start;
        while index < end {
            let ch = text[index..].chars().next().expect("source character");
            let next = index + ch.len_utf8();
            if let Some(quote) = self.quote {
                if self.escaped {
                    if self.form_quote && ch == '@' {
                        self.complex = true;
                        return;
                    }
                    self.escaped = false;
                } else if ch == '\\' {
                    self.escaped = true;
                } else if self.form_quote && matches!(ch, '%' | '{') {
                    self.complex = true;
                    return;
                } else if ch == quote {
                    self.quote = None;
                    self.form_quote = false;
                }
            } else {
                if ch == '\'' {
                    if self.after_at {
                        self.complex = true;
                        return;
                    }
                    if self.pending_single {
                        self.after_at = false;
                        index = next;
                        continue;
                    }
                    let command = text.split_whitespace().next().unwrap_or_default();
                    let command = command.to_uppercase();
                    if crate::commands::print::standard(&command).is_none()
                        || command.starts_with("PRINTV")
                        || command.starts_with("PRINTSINGLEV")
                        || command == "HTML_PRINT"
                    {
                        self.complex = true;
                        return;
                    }
                    if crate::source::has_closing_single_quote(&text[index + 1..]) {
                        self.quote = Some('\'');
                    } else {
                        self.pending_single = true;
                    }
                } else if ch == '"' {
                    if self.after_at
                        && let Some((form_end, pending)) =
                            stable_continuation_form_end(text, index - 1, end, 0)
                    {
                        self.pending_form |= pending;
                        self.after_at = false;
                        index = form_end;
                        continue;
                    }
                    self.quote = Some('"');
                    self.form_quote = self.after_at;
                } else if ch == ';' && self.comment.is_none() {
                    self.comment = Some(index);
                    if stop_at_comment {
                        return;
                    }
                }
                self.after_at = ch == '@';
            }
            index = next;
        }
    }
}

fn assemble_continuation(
    lines: &[&str],
    closings: &[Option<usize>],
    index: usize,
    separator: &str,
    debug_mode: bool,
) -> Result<Option<(String, usize, bool)>, usize> {
    let Some(prefix) = continuation_prefix(lines[index]) else {
        return Ok(None);
    };
    let Some(end) = closings[index] else {
        return Ok(None);
    };
    if let Some(nested) = lines[index + 1..end]
        .iter()
        .position(|line| line.trim_start() == "{")
    {
        return Err(index + nested + 1);
    }
    let bare = prefix.is_empty();
    let mut joined = prefix.to_owned();
    let mut has_part = false;
    let mut literal_semicolons = false;
    let mut comment_state = ContinuationCommentState::default();
    comment_state.scan(&joined, 0, joined.len(), false);
    let mut complex_tail = None;
    for part in &lines[index + 1..end] {
        let trimmed = part.trim_start();
        let marker =
            trimmed.starts_with(";!;") || trimmed.starts_with(";^;") || trimmed.starts_with(";#;");
        let active_marker = if !marker {
            false
        } else if comment_state.complex
            || comment_state.pending_single && part.contains('\'')
            || comment_state.pending_form && part.contains(['"', '\\'])
        {
            let prefix = if literal_semicolons {
                joined.replace(';', " ")
            } else {
                joined.clone()
            };
            let probe = format!("{prefix} {part}");
            strip_comment(&probe).len() == joined.len() + 1 + part.len() - trimmed.len()
        } else {
            (literal_semicolons || comment_state.comment.is_none()) && comment_state.quote.is_none()
        };
        let part = if active_marker {
            if trimmed.starts_with(";#;") && !debug_mode {
                continue;
            }
            &trimmed[3..]
        } else {
            part
        };
        let before = joined.len();
        let previous_state = comment_state.clone();
        let delimiter = if bare { separator } else { " " };
        if !benign_continuation_text(part) {
            complex_tail = None;
        }
        if has_part || !joined.is_empty() {
            joined.push_str(delimiter);
        }
        let offset = joined.len();
        joined.push_str(if bare { part } else { part.trim() });
        let first_literal =
            part.contains(';') && bare && !has_part && preserves_literal_print_semicolons(&joined);
        comment_state.scan(&joined, before, offset, false);
        if literal_semicolons {
            comment_state.comment = None;
        }
        let stop_at_comment =
            part.contains(';') && !first_literal && comment_state.comment.is_none();
        comment_state.scan(&joined, offset, joined.len(), stop_at_comment);
        let clean_len = if !part.contains(';') {
            joined.len()
        } else if first_literal {
            literal_semicolons = true;
            crate::lexer::strip_line_comment(&joined).len()
        } else if !comment_state.complex {
            comment_state.comment.unwrap_or(joined.len())
        } else if let Some(Some(tail)) = complex_tail {
            match tail {
                ComplexContinuationTail::Comment => offset + joined[offset..].find(';').unwrap(),
                ComplexContinuationTail::Retain => joined.len(),
                ComplexContinuationTail::Prior(index) => index,
            }
        } else if literal_semicolons {
            let mut probe = joined.as_bytes().to_vec();
            for byte in &mut probe[..offset] {
                if *byte == b';' {
                    *byte = b' ';
                }
            }
            strip_comment(std::str::from_utf8(&probe).expect("source text")).len()
        } else {
            strip_comment(&joined).len()
        };
        if part.trim_start().starts_with(';')
            && clean_len <= offset + part.len() - part.trim_start().len()
        {
            joined.truncate(before);
            comment_state = previous_state;
            continue;
        }
        has_part = true;
        let appended_len = joined.len();
        if clean_len >= offset {
            joined.truncate(clean_len);
        }
        if joined.len() < appended_len || literal_semicolons {
            comment_state = previous_state;
            comment_state.scan(&joined, before, joined.len(), false);
        }
        if comment_state.complex
            && complex_tail.is_none()
            && (comment_state.pending_single || comment_state.pending_form)
        {
            comment_state = ContinuationCommentState::default();
            comment_state.scan(&joined, 0, joined.len(), false);
        }
        if literal_semicolons {
            comment_state.comment = None;
        }
        if comment_state.complex && complex_tail.is_none() {
            complex_tail = Some(complex_continuation_tail(
                &joined,
                delimiter,
                literal_semicolons,
            ));
        }
    }
    if bare && has_part {
        joined.push_str(separator);
    }
    if !bare && joined.ends_with(',') {
        joined.pop();
    }
    Ok(Some((joined, end, bare)))
}

fn continuation_prefix(line: &str) -> Option<&str> {
    let prefix = strip_comment(line)
        .trim()
        .strip_suffix('{')
        .map(str::trim_end)?;
    (!contains_unclosed_brace(prefix)).then_some(prefix)
}

fn contains_unclosed_brace(text: &str) -> bool {
    crate::form::with_form_scan_budget(text, || contains_unclosed_brace_inner(text)).unwrap_or(true)
}

fn contains_unclosed_brace_inner(text: &str) -> bool {
    let mut quote = None;
    let mut depth = 0_usize;
    let mut escaped = false;
    let mut cursor = 0;
    let mut no_closing_single_quote = false;
    while cursor < text.len() {
        if quote.is_none()
            && (text[cursor..].starts_with("@\"") || text[cursor..].starts_with("@'"))
            && let Some(end) = crate::argument::form_string_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        let value = text[cursor..]
            .chars()
            .next()
            .expect("continuation character");
        cursor += value.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
            continue;
        }
        match value {
            '"' => quote = Some(value),
            '\'' if !no_closing_single_quote => {
                if crate::source::has_closing_single_quote(&text[cursor..]) {
                    quote = Some(value);
                } else {
                    no_closing_single_quote = true;
                }
            }
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth != 0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MacroExpansionError {
    PassLimit,
    SizeLimit,
    FormScan,
}

fn expand_macros<'a>(
    source: &'a str,
    macros: &mut MacroTable,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    expand_macros_in(source, macros, false)
}

fn expand_macros_in<'a>(
    source: &'a str,
    macros: &mut MacroTable,
    form: bool,
) -> Result<Cow<'a, str>, MacroExpansionError> {
    if macros.definitions.is_empty() {
        return Ok(Cow::Borrowed(source));
    }
    crate::form::with_form_scan_budget(source, || {
        let mut text = Cow::Borrowed(source);
        let limit = source
            .len()
            .checked_add(MAX_MACRO_EXPANSION_BYTES)
            .ok_or(MacroExpansionError::SizeLimit)?;
        for _ in 0..MAX_MACRO_EXPANSION_PASSES {
            crate::form::credit_form_macro_scan(text.len());
            let output = if form {
                expand_form_macros_once(&text, macros, limit)?
            } else {
                expand_macros_once(&text, macros, limit)?
            };
            crate::form::check_form_scan_budget().map_err(|_| MacroExpansionError::FormScan)?;
            let Some(output) = output else {
                return Ok(text);
            };
            text = Cow::Owned(output);
        }
        Err(MacroExpansionError::PassLimit)
    })
    .map_err(|_| MacroExpansionError::FormScan)?
}

fn expand_macros_once(
    text: &str,
    macros: &mut MacroTable,
    limit: usize,
) -> Result<Option<String>, MacroExpansionError> {
    if !has_macro_expansion(text, macros) {
        return Ok(None);
    }
    if text.len() > MAX_MACRO_EXPANSION_BYTES {
        return Err(MacroExpansionError::SizeLimit);
    }
    let mut output = String::new();
    output
        .try_reserve(text.len())
        .map_err(|_| MacroExpansionError::SizeLimit)?;
    let mut changed = false;
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("\\@")
            && let Some(end) = crate::form::form_ternary_end(text, cursor)
        {
            if let Some(expanded) = expand_form_macros_once(&text[cursor..end], macros, limit)? {
                push_macro_expansion(&mut output, &expanded, limit)?;
                changed = true;
            } else {
                push_macro_expansion(&mut output, &text[cursor..end], limit)?;
            }
            cursor = end;
            continue;
        }
        if let Some(delimiter) = rest
            .strip_prefix('@')
            .and_then(|rest| rest.chars().next())
            .filter(|value| matches!(value, '"' | '\''))
        {
            push_macro_expansion(&mut output, "@", limit)?;
            push_macro_expansion(&mut output, delimiter.encode_utf8(&mut [0; 4]), limit)?;
            cursor += 1 + delimiter.len_utf8();
            while cursor < text.len() {
                let rest = &text[cursor..];
                let value = rest.chars().next().expect("form string character");
                if rest.starts_with("\\@")
                    && let Some(end) = crate::form::form_ternary_end(text, cursor)
                {
                    if let Some(expanded) =
                        expand_form_macros_once(&text[cursor..end], macros, limit)?
                    {
                        push_macro_expansion(&mut output, &expanded, limit)?;
                        changed = true;
                    } else {
                        push_macro_expansion(&mut output, &text[cursor..end], limit)?;
                    }
                    cursor = end;
                    continue;
                }
                if value == delimiter {
                    push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
                    cursor += value.len_utf8();
                    break;
                }
                if value == '\\' {
                    push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
                    cursor += value.len_utf8();
                    if let Some(escaped) = text[cursor..].chars().next() {
                        push_macro_expansion(&mut output, escaped.encode_utf8(&mut [0; 4]), limit)?;
                        cursor += escaped.len_utf8();
                    }
                    continue;
                }
                if matches!(value, '%' | '{') {
                    let close = if value == '%' { '%' } else { '}' };
                    let body_start = cursor + value.len_utf8();
                    if let Some(body_end) =
                        crate::form::form_expression_end(text, body_start, close)
                    {
                        push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
                        let body = &text[body_start..body_end];
                        if let Some(expanded) = expand_macros_once(body, macros, limit)? {
                            push_macro_expansion(&mut output, &expanded, limit)?;
                            changed = true;
                        } else {
                            push_macro_expansion(&mut output, body, limit)?;
                        }
                        push_macro_expansion(&mut output, close.encode_utf8(&mut [0; 4]), limit)?;
                        cursor = body_end + close.len_utf8();
                        continue;
                    }
                }
                push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
                cursor += value.len_utf8();
            }
            continue;
        }
        let value = rest.chars().next().expect("source character");
        if value == '\''
            && let Some(end) = crate::comma_literal_at(text, cursor)
        {
            push_macro_expansion(&mut output, &text[cursor..end], limit)?;
            cursor = end;
            continue;
        }
        if matches!(value, '"' | '\'') {
            let delimiter = value;
            push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
            cursor += value.len_utf8();
            let mut escaped = false;
            while cursor < text.len() {
                let quoted = text[cursor..].chars().next().expect("quoted character");
                push_macro_expansion(&mut output, quoted.encode_utf8(&mut [0; 4]), limit)?;
                cursor += quoted.len_utf8();
                if escaped {
                    escaped = false;
                } else if quoted == '\\' {
                    escaped = true;
                } else if quoted == delimiter {
                    break;
                }
            }
            continue;
        }
        if identifier_start(value) {
            let start = cursor;
            cursor += value.len_utf8();
            while cursor < text.len() {
                let next = text[cursor..].chars().next().expect("identifier character");
                if !identifier_part(next) {
                    break;
                }
                cursor += next.len_utf8();
            }
            let token = &text[start..cursor];
            if macros.resolve(token) {
                let replacement = macros.replacement(token).unwrap_or_default();
                push_macro_expansion(&mut output, replacement, limit)?;
                changed = true;
            } else {
                push_macro_expansion(&mut output, token, limit)?;
            }
            continue;
        }
        push_macro_expansion(&mut output, value.encode_utf8(&mut [0; 4]), limit)?;
        cursor += value.len_utf8();
    }
    Ok(changed.then_some(output))
}

fn has_macro_expansion(text: &str, macros: &mut MacroTable) -> bool {
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("\\@")
            && let Some(end) = crate::form::form_ternary_end(text, cursor)
        {
            if has_form_macro_expansion(&text[cursor..end], macros) {
                return true;
            }
            cursor = end;
            continue;
        }
        if let Some(delimiter) = rest
            .strip_prefix('@')
            .and_then(|rest| rest.chars().next())
            .filter(|value| matches!(value, '"' | '\''))
        {
            cursor += 1 + delimiter.len_utf8();
            while cursor < text.len() {
                let rest = &text[cursor..];
                let value = rest.chars().next().expect("form string character");
                if rest.starts_with("\\@")
                    && let Some(end) = crate::form::form_ternary_end(text, cursor)
                {
                    if has_form_macro_expansion(&text[cursor..end], macros) {
                        return true;
                    }
                    cursor = end;
                    continue;
                }
                if value == delimiter {
                    cursor += value.len_utf8();
                    break;
                }
                if value == '\\' {
                    cursor += value.len_utf8();
                    if let Some(escaped) = text[cursor..].chars().next() {
                        cursor += escaped.len_utf8();
                    }
                    continue;
                }
                if matches!(value, '%' | '{') {
                    let close = if value == '%' { '%' } else { '}' };
                    let body_start = cursor + value.len_utf8();
                    if let Some(body_end) =
                        crate::form::form_expression_end(text, body_start, close)
                    {
                        if has_macro_expansion(&text[body_start..body_end], macros) {
                            return true;
                        }
                        cursor = body_end + close.len_utf8();
                        continue;
                    }
                }
                cursor += value.len_utf8();
            }
            continue;
        }
        let value = rest.chars().next().expect("source character");
        if value == '\''
            && let Some(end) = crate::comma_literal_at(text, cursor)
        {
            cursor = end;
            continue;
        }
        if matches!(value, '"' | '\'') {
            let delimiter = value;
            cursor += value.len_utf8();
            let mut escaped = false;
            while cursor < text.len() {
                let quoted = text[cursor..].chars().next().expect("quoted character");
                cursor += quoted.len_utf8();
                if escaped {
                    escaped = false;
                } else if quoted == '\\' {
                    escaped = true;
                } else if quoted == delimiter {
                    break;
                }
            }
            continue;
        }
        if identifier_start(value) {
            let start = cursor;
            cursor += value.len_utf8();
            while cursor < text.len() {
                let next = text[cursor..].chars().next().expect("identifier character");
                if !identifier_part(next) {
                    break;
                }
                cursor += next.len_utf8();
            }
            if macros.resolve(&text[start..cursor]) {
                return true;
            }
            continue;
        }
        cursor += value.len_utf8();
    }
    false
}

fn push_macro_expansion(
    output: &mut String,
    value: &str,
    limit: usize,
) -> Result<(), MacroExpansionError> {
    let length = output
        .len()
        .checked_add(value.len())
        .filter(|length| *length <= limit)
        .ok_or(MacroExpansionError::SizeLimit)?;
    output
        .try_reserve(length - output.len())
        .map_err(|_| MacroExpansionError::SizeLimit)?;
    output.push_str(value);
    Ok(())
}

fn identifier_start(value: char) -> bool {
    value == '_' || !value.is_ascii() || value.is_ascii_alphabetic()
}

fn identifier_part(value: char) -> bool {
    identifier_start(value) || value.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::{ProgramSource, ProjectConfig, ProjectConfigValue, SourceRename};

    use super::{
        MAX_MACRO_EXPANSION_BYTES, PreprocessorSession, TextBudget, apply_renames,
        preprocess_sources, preprocess_sources_with_config, replace_rename_tokens,
    };

    #[test]
    fn bounds_nested_form_scans_in_continuations() {
        let malformed = format!("({})", "@\"{@'{".repeat(500));
        assert!(super::contains_unclosed_brace(&malformed));
        assert!(!super::contains_unclosed_brace("VALUE = @\"{1}\""));
        assert!(super::contains_unclosed_brace("VALUE = {"));
        let repeated = format!("{}{{", "\\'".repeat(16_000));
        assert!(super::contains_unclosed_brace(&repeated));
    }

    #[test]
    fn expands_erh_macros_outside_strings_and_filters_blocks() {
        let sources = vec![
            ProgramSource {
                path: "ERB/CONFIG.ERH".into(),
                text: "#DEFINE ENABLED\n#DEFINE VALUE 40 + 2\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@SYSTEM_TITLE\n[IF ENABLED]\nPRINTVL VALUE\n[ELSE]\nPRINTVL 0\n[ENDIF]\nPRINTL \"VALUE\"\n[SKIPSTART]\nPRINTL hidden\n;!;PRINTL forced\n[SKIPEND]\nRETURN\n"
                    .into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert_eq!(output.macro_names, ["ENABLED", "VALUE"]);
        assert!(output.sources[1].text.contains("PRINTVL 40 + 2"));
        assert!(output.sources[1].text.contains("PRINTL \"VALUE\""));
        assert!(!output.sources[1].text.contains("PRINTVL 0"));
        assert!(!output.sources[1].text.contains("PRINTL hidden"));
        assert!(!output.sources[1].text.contains("PRINTL forced"));
        assert_eq!(
            output.sources[1].text.lines().count(),
            sources[1].text.lines().count()
        );
    }

    #[test]
    fn bounds_recursive_form_macro_scanning() {
        let sources = vec![
            ProgramSource {
                path: "MACRO.ERH".into(),
                text: "#DEFINE FORMTOKEN \\@ A ? FORMTOKEN FORMTOKEN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "MAIN.ERB".into(),
                text: "PRINTFORM {FORMTOKEN}\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false)
            .expect("recursive form macro must remain bounded");
        assert!(
            output.sources[1]
                .text
                .contains("\\@ A ? FORMTOKEN FORMTOKEN")
        );
    }

    #[test]
    fn keeps_self_named_literal_form_macros() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE FORMTOKEN \\@ 1 ? FORMTOKEN # no \\@\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "PRINTFORM {FORMTOKEN}\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("literal form branch must not recurse");
        assert!(
            output.sources[1]
                .text
                .contains("\\@ 1 ? FORMTOKEN # no \\@")
        );
    }

    #[test]
    fn keeps_long_valid_form_macro_expansions() {
        let replacement = format!("\\@ 1 ? {} # no \\@", "x".repeat(5000));
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: format!("#DEFINE FORMTOKEN {replacement}\n"),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "PRINTFORM {FORMTOKEN}\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("long valid form macro must expand");
        assert!(output.sources[1].text.contains(&replacement));
    }

    #[test]
    fn expands_macro_chain_with_a_long_quoted_form_expression() {
        let definitions = (0..60)
            .map(|i| {
                format!(
                    "#DEFINE M{i} {}\n",
                    if i == 59 {
                        "1".into()
                    } else {
                        format!("M{}", i + 1)
                    }
                )
            })
            .collect::<String>();
        let source = format!(
            "@SYSTEM_TITLE\nPRINTFORML {{M0 + STRLENS(\"{}\")}}\nRETURN\n",
            "x".repeat(20_000)
        );
        let sources = vec![
            ProgramSource {
                path: "MACRO.ERH".into(),
                text: definitions,
                layer: 0,
            },
            ProgramSource {
                path: "MAIN.ERB".into(),
                text: source,
                layer: 0,
            },
        ];
        let output =
            preprocess_sources(&sources, &[], false).expect("bounded linear macro expansion");
        assert!(output.sources[1].text.contains("{1 + STRLENS("));
        let program = crate::compile_bundle(crate::ProgramBundle {
            sources,
            ..crate::ProgramBundle::default()
        })
        .expect("compile expanded form");
        assert!(program.skipped_functions.is_empty());
    }

    #[test]
    fn expands_a_long_quoted_form_macro_from_a_short_source() {
        let definitions = format!("#DEFINE BIG \"{}\"\n", "x".repeat(1_001_000));
        let sources = vec![
            ProgramSource {
                path: "MACRO.ERH".into(),
                text: definitions,
                layer: 0,
            },
            ProgramSource {
                path: "MAIN.ERB".into(),
                text: "@SYSTEM_TITLE\nPRINTFORML {BIG}\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let output =
            preprocess_sources(&sources, &[], false).expect("bounded large macro expansion");
        assert!(output.sources[1].text.len() > 1_001_000);
        let program = crate::compile_bundle(crate::ProgramBundle {
            sources,
            ..crate::ProgramBundle::default()
        })
        .expect("compile expanded large form");
        assert!(program.skipped_functions.is_empty());
    }

    #[test]
    fn handles_retained_compiler_timeout_artifact() {
        let sources = vec![
            ProgramSource {
                path: "REVIEW.ERH".into(),
                text: "#DEFINE \u{fffd}\u{fffd}  LU\u{14}\u{fffd}\u{fffd}@E\u{fffd}\u{fffd}NE \u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}oDOBASE  LU=D\\@\u{fffd}\u{fffd}  NDIM /rL?U=D\\\0\0".into(),
                layer: 0,
            },
            ProgramSource {
                path: "REVIEW.ERB".into(),
                text: "\u{fffd}\0\0\0\0\0\0\0\0\0\0\0\0\0I \u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}oDOODENE FINE \u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}oDOBASE  LU\u{14}\u{fffd}\u{fffd}@E\u{fffd}\u{fffd}\u{fffd}\u{fffd}\n".into(),
                layer: 0,
            },
        ];
        let result = preprocess_sources(&sources, &[], false);
        assert!(result.is_err());
    }

    #[test]
    fn keeps_print_literals_opaque_without_hiding_nested_expression_macros() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE TOKEN 9\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTVL FUNC('x', 2)\nPRINTVL 'prefix, TOKEN\nPRINTVL 'first, TOKEN, 'second, TOKEN\nPRINTVL 'terminal TOKEN; text\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("print literal macro boundaries");
        let text = &output.sources[1].text;
        assert!(text.contains("PRINTVL FUNC('x', 2)"));
        assert!(text.contains("PRINTVL 'prefix, 9"));
        assert!(text.contains("PRINTVL 'first, 9, 'second, 9"));
        assert!(text.contains("PRINTVL 'terminal TOKEN; text"));
    }

    #[test]
    fn bounds_exponential_macro_expansion_before_the_pass_limit() {
        let errors = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE VALUE VALUE VALUE\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTVL VALUE\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect_err("exponential macro expansion must be bounded");
        assert!(
            errors
                .iter()
                .any(|diagnostic| diagnostic.code == "E_MACRO_EXPANSION_SIZE")
        );
    }

    #[test]
    fn preserves_macro_free_physical_lines_larger_than_the_macro_limit() {
        let mut text = String::with_capacity(MAX_MACRO_EXPANSION_BYTES + 32);
        text.push_str("@MAIN\nPRINTL \"");
        text.push_str(&"x".repeat(MAX_MACRO_EXPANSION_BYTES + 1));
        text.push_str("\"\n");
        let output = preprocess_sources(
            &[ProgramSource {
                path: "MAIN.ERB".into(),
                text: text.clone(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("macro-free source below the total size limit");
        assert_eq!(output.sources[0].text, text);
    }

    #[test]
    fn rejects_macros_on_physical_lines_larger_than_the_macro_limit() {
        let mut text = String::with_capacity(MAX_MACRO_EXPANSION_BYTES + 48);
        text.push_str("@MAIN\nPRINTVL \"");
        text.push_str(&"x".repeat(MAX_MACRO_EXPANSION_BYTES + 1));
        text.push_str("\" TOKEN\n");
        let errors = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE TOKEN expanded\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text,
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect_err("macro-bearing large physical line");
        assert!(
            errors
                .iter()
                .any(|diagnostic| diagnostic.code == "E_MACRO_EXPANSION_SIZE")
        );
    }

    #[test]
    fn does_not_expand_macros_inside_comments() {
        let sources = vec![
            ProgramSource {
                path: "ERB/MACRO.ERH".into(),
                text: "#DEFINE LEFT_TOKEN RIGHT_TOKEN\n#DEFINE RIGHT_TOKEN LEFT_TOKEN\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n; LEFT_TOKEN\nPRINTL visible\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).expect("comment macro tokens");
        assert!(output.sources[1].text.contains("PRINTL visible"));
        assert!(!output.sources[1].text.contains("LEFT_TOKEN"));
    }

    #[test]
    fn does_not_expand_first_command_word_but_expands_arguments() {
        let sources = vec![
            ProgramSource {
                path: "ERB/MACRO.ERH".into(),
                text: "#DEFINE DO_PRINT PRINTL\n#DEFINE VALUE expanded\n#DEFINE LEFT_TOKEN RIGHT_TOKEN\n#DEFINE RIGHT_TOKEN LEFT_TOKEN\n"
                    .into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\nDO_PRINT VALUE\nPRINTL VALUE\nDO_PRINT left;right\nRETURN\n"
                    .into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).expect("command word");
        let text = &output.sources[1].text;
        assert!(text.contains("DO_PRINT expanded"));
        assert!(text.contains("PRINTL VALUE"));
        assert!(text.contains("DO_PRINT left"));
        assert!(!text.contains("PRINTL left;right"));
        assert!(!text.contains("LEFT_TOKEN"));
    }

    #[test]
    fn expands_timed_string_input_expressions_and_form_defaults_separately() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE TIMEOUT 1000\n#DEFINE DEFAULT choice\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nTINPUTS TIMEOUT, value:%DEFAULT%, 1, TIMEOUT\nRETURN\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("timed string input macros");
        assert!(
            output.sources[1]
                .text
                .contains("TINPUTS 1000, value:%choice%, 1, 1000")
        );
    }

    #[test]
    fn expands_macro_assignment_targets() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE ALIAS VALUE\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "#DIM VALUE\n@MAIN\nALIAS = 4\nRETURN\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("assignment macro");
        assert!(output.sources[1].text.contains("VALUE = 4"));
        assert!(!output.sources[1].text.contains("ALIAS = 4"));
    }

    #[test]
    fn does_not_apply_later_header_macros_to_earlier_header_lines() {
        let sources = vec![
            ProgramSource {
                path: "ERB/FIRST.ERH".into(),
                text: "#DIM BEFORE, VALUE\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SECOND.ERH".into(),
                text: "#DEFINE VALUE 7\n#DIM AFTER, VALUE\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\nPRINTVL VALUE\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).expect("ordered macros");
        assert!(output.sources[0].text.contains("#DIM BEFORE, VALUE"));
        assert!(output.sources[1].text.contains("#DIM AFTER, 7"));
        assert!(output.sources[2].text.contains("PRINTVL 7"));
    }

    #[test]
    fn expands_ascii_and_unicode_macros_case_insensitively() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE ASCII_NAME 1\n#DEFINE 한글이름 2\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTVL ascii_name\nPRINTVL 한글이름\nPRINTL 일반문장\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("mixed macro names");
        let text = &output.sources[1].text;
        assert!(text.contains("PRINTVL 1"));
        assert!(text.contains("PRINTVL 2"));
        assert!(text.contains("PRINTL 일반문장"));
    }

    #[test]
    fn keeps_unicode_macro_names_ordinal_case_distinct() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE STRASSE 1\n#DEFINE Straße 2\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTVL Straße\nPRINTVL STRASSE\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("non-expanding case-insensitive macro keys");
        let text = &output.sources[1].text;
        assert!(text.contains("PRINTVL 2"));
        assert!(text.contains("PRINTVL 1"));
        assert_eq!(output.macro_names, ["STRASSE", "Straße"]);
    }

    #[test]
    fn preserves_macro_source_spelling_for_introspection() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE MiXeD 1\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTVL MiXeD\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("mixed-case macro");
        assert_eq!(output.macro_names, ["MiXeD"]);
        assert!(output.sources[1].text.contains("PRINTVL 1"));
    }

    #[test]
    fn expands_form_expressions_without_touching_form_literals_or_nested_strings() {
        let output = preprocess_sources(
            &[
                ProgramSource {
                    path: "MACRO.ERH".into(),
                    text: "#DEFINE TOKEN EXPANDED\n".into(),
                    layer: 0,
                },
                ProgramSource {
                    path: "MAIN.ERB".into(),
                    text: "@MAIN\nPRINTSL @\"TOKEN:%TOKEN%:%FUNC(\"TOKEN\")%\"\n".into(),
                    layer: 0,
                },
            ],
            &[],
            false,
        )
        .expect("form macro expansion");
        assert!(
            output.sources[1]
                .text
                .contains("@\"TOKEN:%EXPANDED%:%FUNC(\"TOKEN\")%\"")
        );
    }

    #[test]
    fn recognizes_forced_skip_delimiters_before_comment_filtering() {
        let output = preprocess_sources(
            &[ProgramSource {
                path: "forced-skip.erb".into(),
                text: "@MAIN\n;!;[SKIPSTART]\nPRINTL hidden\n;!;[SKIPEND]\nPRINTL visible\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("forced skip delimiters");
        assert!(!output.sources[0].text.contains("hidden"));
        assert!(output.sources[0].text.contains("PRINTL visible"));
    }

    #[test]
    fn recognizes_both_forced_line_prefixes_outside_skipped_blocks() {
        let output = preprocess_sources(
            &[ProgramSource {
                path: "forced-prefixes.erb".into(),
                text: "@MAIN\n;^;PRINTL caret\n;!;PRINTL bang\n[SKIPSTART]\n;^;PRINTL hidden\n;!;PRINTL hidden too\n[SKIPEND]\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("forced prefixes");
        let text = &output.sources[0].text;
        assert!(text.contains("PRINTL caret"));
        assert!(text.contains("PRINTL bang"));
        assert!(!text.contains("PRINTL hidden"));
        assert!(!text.contains("PRINTL hidden too"));
    }

    #[test]
    fn normalizes_crlf_and_lone_cr_once() {
        let output = preprocess_sources(
            &[ProgramSource {
                path: "mixed.erb".into(),
                text: "@MAIN\r\nPRINTL one\rPRINTL two\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("mixed newlines");
        assert_eq!(output.sources[0].text, "@MAIN\nPRINTL one\nPRINTL two\n");
    }

    #[test]
    fn collapses_multiline_declaration_blocks_without_shifting_lines() {
        let sources = vec![ProgramSource {
            path: "ERB/VALUES.ERH".into(),
            text: "{\n#DIMS CONST NAMES =\n  \"a\", \"b\",\n  \"c\"\n}\n#DIM AFTER = 1\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(
            output.sources[0]
                .text
                .contains("#DIMS CONST NAMES =   \"a\", \"b\",   \"c\"")
        );
        assert!(output.sources[0].text.contains("#DIM AFTER = 1"));
        assert_eq!(
            output.sources[0].text.lines().count(),
            sources[0].text.lines().count()
        );
    }

    #[test]
    fn collapses_any_braced_continuation() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\n{\nCALL TEST, 1,\n2\n}\n{\nSIF A\n|| B\n}\nRETURN\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(output.sources[0].text.contains("CALL TEST, 1, 2"));
        assert!(output.sources[0].text.contains("SIF A || B"));
        assert_eq!(
            output.sources[0].text.lines().count(),
            sources[0].text.lines().count()
        );
    }

    #[test]
    fn preprocesses_continued_statements_as_logical_lines() {
        let sources = vec![
            ProgramSource { path: "ERB/HEAD.ERH".into(), text: "{\n#DEFINE VALUE\n42\n}\n".into(), layer: 0 },
            ProgramSource { path: "ERB/MAIN.ERB".into(), text: "@MAIN\n{\n; comment\nPRINTVL\nVALUE ; comment\n}\n{\nPRINTL A\n[IF_DEBUG]\nB\n[ENDIF]\n}\n{\nPRINTSL \"literal\ntext; rest\"\n}\n{\nPRINTFORM {STRFORM(@\"a;\nb\")}\n}\n{\nPRINTFORM A;B\nC ; comment\n}\nRETURN\n".into(), layer: 0 },
        ];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        let text = &output.sources[1].text;
        assert!(text.contains("PRINTVL 42"), "{text}");
        assert!(text.contains("PRINTL A [IF_DEBUG] B [ENDIF]"), "{text}");
        assert!(text.contains("PRINTSL \"literal text; rest\""), "{text}");
        assert!(text.contains("a; b"), "{text}");
        assert!(text.contains("PRINTFORM A;B C"), "{text}");
        assert_eq!(text.lines().count(), sources[1].text.lines().count());
    }

    #[test]
    fn continuation_comments_track_quotes_and_forced_markers() {
        let lines = [
            "{",
            "VALUE = \"start",
            ";!; middle",
            "end\"; comment",
            ";^;VALUE",
            "}",
        ];
        let result = super::assemble_continuation(
            &lines,
            &super::continuation_closings(&lines),
            0,
            " ",
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.0, "VALUE = \"start ;!; middle end\" VALUE ");

        let lines = ["{", "VALUE = @'%F('a;b')%'; comment", "C; comment", "}"];
        let result = super::assemble_continuation(
            &lines,
            &super::continuation_closings(&lines),
            0,
            " ",
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.0, "VALUE = @'%F('a;b')%' C ");
    }

    #[test]
    fn continuation_retains_print_semicolons_across_comment_lines() {
        let mut lines = vec!["{", "PRINTFORM A;B"];
        lines.extend(std::iter::repeat_n("C;comment's \"quote\"", 32_000));
        lines.push("}");
        let result = super::assemble_continuation(
            &lines,
            &super::continuation_closings(&lines),
            0,
            " ",
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.0, format!("PRINTFORM A;B {}", "C ".repeat(32_000)));
    }

    #[test]
    fn continuation_tracks_apostrophes_and_form_strings_across_comment_lines() {
        for first in [
            "PRINTFORM It's",
            r#"PRINTFORM {STRFORM(@"abc")}"#,
            r#"PRINTFORM {STRFORM(@"%F("a;b")%")}"#,
            r#"PRINTFORM {STRFORM(@"%STRFORM(@"x")%")}"#,
            r#"PRINTFORM {STRFORM(@"%STRFORM(@'x')%")}"#,
            r#"PRINTFORM {STRFORM(@'%F('a;b')%')}"#,
            r#"PRINTFORM {STRFORM(@"%STRFORM(@"\@1?yes#no\@")%")}"#,
            r#"PRINTFORM {STRFORM(@"\@1?yes#no\@")}"#,
        ] {
            let mut lines = vec!["{", first];
            lines.extend(std::iter::repeat_n("C;comment", 32_000));
            lines.push("}");
            let result = super::assemble_continuation(
                &lines,
                &super::continuation_closings(&lines),
                0,
                " ",
                false,
            )
            .unwrap()
            .unwrap();
            assert_eq!(result.0, format!("{first} {}", "C ".repeat(32_000)));
        }
    }

    #[test]
    fn continuation_keeps_literal_semicolons_inside_open_form_strings() {
        let first = r#"PRINTFORM A;@"%F('open"#;
        let mut lines = vec!["{", first];
        lines.extend(std::iter::repeat_n("C;comment", 32_000));
        lines.extend([r#"')%""#, "}"]);
        let result = super::assemble_continuation(
            &lines,
            &super::continuation_closings(&lines),
            0,
            " ",
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            result.0,
            format!("{first} {}')%\" ", "C;comment ".repeat(32_000))
        );
    }

    #[test]
    fn rejects_nested_braced_continuations() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\n{\nPRINTL one\n{\nPRINTL two\n}\nPRINTL three\n}\nRETURN\n".into(),
            layer: 0,
        }];
        let diagnostics = preprocess_sources(&sources, &[], false).expect_err("nested block");
        assert_eq!(diagnostics[0].code, "E_PP_CONTINUATION_NESTED");
        assert_eq!(diagnostics[0].span.line, 4);
    }

    #[test]
    fn uses_the_configured_separator_for_standard_continuations() {
        let mut config = ProjectConfig::default();
        config.runtime_values.insert(
            "ReplaceContinuationBR".into(),
            ProjectConfigValue::String("\"|\"".into()),
        );
        let output = preprocess_sources_with_config(
            &[ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n{\nCALL TEST, 1,\n2\n}\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
            &config,
        )
        .unwrap();
        assert!(output.sources[0].text.contains("CALL TEST, 1,|2|"));
    }

    #[test]
    fn preserves_standard_continuation_lines_before_joining() {
        let mut config = ProjectConfig::default();
        config.runtime_values.insert(
            "ReplaceContinuationBR".into(),
            ProjectConfigValue::String("\"|\"".into()),
        );
        let output = preprocess_sources_with_config(
            &[ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n{\n  left\n\n  right,\n}\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
            &config,
        )
        .unwrap();
        assert!(output.sources[0].text.contains("  left||  right,|"));
    }

    #[test]
    fn does_not_treat_braces_inside_print_art_as_continuations() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nIF 1\n{\nIF 1\n && 1\n}\nPRINTW {{ art {\nENDIF\nRETURN\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).expect("print art braces");
        assert!(output.sources[0].text.contains("PRINTW {{ art {"));
        assert_eq!(output.sources[0].text.lines().count(), 9);
    }

    #[test]
    fn accepts_quoted_braces_before_a_continuation_suffix() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nPRINTFORM \"{literal}\" {\n  continued\n}\nRETURN\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).expect("quoted continuation");
        assert!(
            output.sources[0]
                .text
                .contains("PRINTFORM \"{literal}\" continued")
        );
    }

    #[test]
    fn distinguishes_completed_form_fields_from_unclosed_print_art() {
        assert_eq!(
            super::continuation_prefix("PRINTFORM value={1+2} {"),
            Some("PRINTFORM value={1+2}")
        );
        assert_eq!(super::continuation_prefix("PRINTW don't {{ art {"), None);
    }

    #[test]
    fn collapses_command_suffixed_braced_continuations() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nPRINTFORML {\n  long text,\n  continued\n}\nRETURN\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(
            output.sources[0]
                .text
                .contains("PRINTFORML long text, continued")
        );
        assert_eq!(
            output.sources[0].text.lines().count(),
            sources[0].text.lines().count()
        );
    }

    #[test]
    fn discards_the_continuation_comma_at_the_end_of_a_braced_block() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nDT_ROW_ADD \"tips\", {\n \"name\", \"value\",\n}\nRETURN\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(
            output.sources[0]
                .text
                .contains("DT_ROW_ADD \"tips\", \"name\", \"value\"")
        );
    }

    #[test]
    fn preserves_many_unclosed_braced_continuations() {
        let source = "BROKEN {\n".repeat(16_384);
        let output = preprocess_sources(
            &[ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: source.clone(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("unclosed continuations remain source text");
        assert_eq!(output.sources[0].text, source);
    }

    #[test]
    fn applies_source_renames_before_macro_expansion() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nPRINTVL [[시간대:낮]]\nPRINTL \"[[표시]]\"\n".into(),
            layer: 0,
        }];
        let renames = vec![
            SourceRename {
                key: "[[시간대:낮]]".into(),
                value: "FLAG:10".into(),
            },
            SourceRename {
                key: "[[표시]]".into(),
                value: "낮".into(),
            },
        ];
        let output = preprocess_sources(&sources, &renames, false).unwrap();
        assert!(output.sources[0].text.contains("PRINTVL FLAG:10"));
        assert!(output.sources[0].text.contains("PRINTL \"낮\""));
    }

    #[test]
    fn rejects_line_breaks_in_source_renames() {
        for (key, value) in [("[[VALUE]]", "1\nBROKEN"), ("[[FIRST\nSECOND]]", "1")] {
            let error = preprocess_sources(
                &[ProgramSource {
                    path: "ERB/MAIN.ERB".into(),
                    text: format!("@MAIN\nPRINTVL {key}\n"),
                    layer: 0,
                }],
                &[SourceRename {
                    key: key.into(),
                    value: value.into(),
                }],
                false,
            )
            .expect_err("multiline source renames must be rejected");
            assert_eq!(error[0].code, "E_SOURCE_RENAME");
        }
    }

    #[test]
    fn streaming_session_renames_headers_before_collecting_macros() {
        let headers = vec![ProgramSource {
            path: "MACRO.ERH".into(),
            text: "#DEFINE [[NAME]] [[VALUE]]\n".into(),
            layer: 0,
        }];
        let body = ProgramSource {
            path: "MAIN.ERB".into(),
            text: "@MAIN\n[IF [[NAME]]]\nPRINTVL [[NAME]]\n[ELSE]\nPRINTVL 0\n[ENDIF]\n".into(),
            layer: 0,
        };
        let renames = vec![
            SourceRename {
                key: "[[NAME]]".into(),
                value: "ANSWER".into(),
            },
            SourceRename {
                key: "[[VALUE]]".into(),
                value: "42".into(),
            },
        ];
        let batch = preprocess_sources(&[headers[0].clone(), body.clone()], &renames, false)
            .expect("batch preprocessing");
        let mut session = PreprocessorSession::new(&headers, &renames, false, true, true)
            .expect("streaming preprocessing");
        let mut diagnostics = Vec::new();
        let output = session.process(1, body, &mut diagnostics);

        assert!(diagnostics.is_empty());
        assert_eq!(session.macro_names(), ["ANSWER"]);
        assert_eq!(output.text, batch.sources[1].text);
        assert!(output.text.contains("PRINTVL 42"));
        assert!(!output.text.contains("PRINTVL 0"));
    }

    #[test]
    fn streaming_session_does_not_recursively_rename_header_macros() {
        let headers = vec![ProgramSource {
            path: "MACRO.ERH".into(),
            text: "#DEFINE VALUE [[A]]\n".into(),
            layer: 0,
        }];
        let renames = vec![
            SourceRename {
                key: "[[A]]".into(),
                value: "[[B]]".into(),
            },
            SourceRename {
                key: "[[B]]".into(),
                value: "C".into(),
            },
        ];
        let mut session = PreprocessorSession::new(&headers, &renames, false, true, true)
            .expect("streaming preprocessing");
        let mut diagnostics = Vec::new();
        let output = session.process(
            1,
            ProgramSource {
                path: "MAIN.ERB".into(),
                text: "@MAIN\nPRINTVL VALUE\n".into(),
                layer: 0,
            },
            &mut diagnostics,
        );

        assert!(diagnostics.is_empty());
        assert!(output.text.contains("PRINTVL [[B]]"));
        assert!(!output.text.contains("PRINTVL C"));
    }

    #[test]
    fn streaming_session_tracks_cumulative_source_budgets() {
        let mut session =
            PreprocessorSession::new(&[], &[], false, true, true).expect("empty session");
        session.rename_budget = TextBudget::new(8);
        session.preprocess_budget = TextBudget::new(8);
        let mut diagnostics = Vec::new();
        for (source_id, name) in [(0, "A"), (1, "B")] {
            let output = session.process(
                source_id,
                ProgramSource {
                    path: format!("{name}.ERB"),
                    text: format!("@{name}\n"),
                    layer: 0,
                },
                &mut diagnostics,
            );
            assert_eq!(output.text, format!("@{name}\n"));
        }
        let output = session.process(
            2,
            ProgramSource {
                path: "C.ERB".into(),
                text: "@C\n".into(),
                layer: 0,
            },
            &mut diagnostics,
        );
        assert!(output.text.is_empty());
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_PREPROCESSOR_SIZE")
        );

        diagnostics.clear();
        let output = session.process(
            0,
            ProgramSource {
                path: "A.ERB".into(),
                text: "@A\n".into(),
                layer: 0,
            },
            &mut diagnostics,
        );
        assert_eq!(output.text, "@A\n");
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn bounds_rename_expansion_per_source_and_in_aggregate() {
        let renames = HashMap::from([("[[X]]".into(), "expanded".into())]);
        assert_eq!(
            replace_rename_tokens("[[X]]", &renames, 8).unwrap(),
            "expanded"
        );
        assert!(replace_rename_tokens("[[X]][[X]]", &renames, 15).is_err());

        let sources = vec![
            ProgramSource {
                path: "A.ERB".into(),
                text: "12345".into(),
                layer: 0,
            },
            ProgramSource {
                path: "B.ERB".into(),
                text: "67890".into(),
                layer: 0,
            },
        ];
        assert!(apply_renames(sources, &[], &mut TextBudget::new(9)).is_err());
    }

    #[test]
    fn replaces_each_rename_token_once_like_emuee() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\nPRINT [[A]] [[A]] [[UNKNOWN]] [[OPEN\n".into(),
            layer: 0,
        }];
        let renames = vec![
            SourceRename {
                key: "[[A]]".into(),
                value: "[[B]]".into(),
            },
            SourceRename {
                key: "[[B]]".into(),
                value: "C".into(),
            },
        ];
        let output = preprocess_sources(&sources, &renames, false).unwrap();
        assert!(
            output.sources[0]
                .text
                .contains("PRINT [[B]] [[B]] [[UNKNOWN]] [[OPEN")
        );
    }

    #[test]
    fn does_not_match_rename_tokens_across_source_lines() {
        let renames = vec![SourceRename {
            key: "[[TOKEN]]".into(),
            value: "replacement".into(),
        }];
        for newline in ["\n", "\r", "\r\n"] {
            let sources = vec![ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: format!("PRINTL [[{newline}PRINTL [[TOKEN]]{newline}"),
                layer: 0,
            }];
            let output = preprocess_sources(&sources, &renames, false).unwrap();
            assert_eq!(output.sources[0].text, "PRINTL [[\nPRINTL replacement\n");
        }
    }

    #[test]
    fn selects_debug_and_release_blocks_from_compile_mode() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\n[IF_DEBUG]\nPRINTL debug\n[ELSE]\nPRINTL release\n[ENDIF]\n[IF_NDEBUG]\nPRINTL ndebug\n[ENDIF]\nRETURN\n".into(),
            layer: 0,
        }];
        let debug = preprocess_sources(&sources, &[], true).unwrap();
        assert!(debug.sources[0].text.contains("PRINTL debug"));
        assert!(!debug.sources[0].text.contains("PRINTL release"));
        assert!(!debug.sources[0].text.contains("PRINTL ndebug"));

        let release = preprocess_sources(&sources, &[], false).unwrap();
        assert!(!release.sources[0].text.contains("PRINTL debug"));
        assert!(release.sources[0].text.contains("PRINTL release"));
        assert!(release.sources[0].text.contains("PRINTL ndebug"));
    }

    #[test]
    fn ignores_macros_declared_in_inactive_header_branches() {
        let sources = vec![
            ProgramSource {
                path: "ERB/CONFIG.ERH".into(),
                text: "[IF_DEBUG]\n#DEFINE VALUE 1\n[ENDIF]\n[SKIPSTART]\n#DEFINE HIDDEN 3\n[SKIPEND]\n#DEFINE VALUE 2\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\nPRINTVL VALUE\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).expect("release macros");
        assert_eq!(output.macro_names, ["VALUE"]);
        assert!(output.sources[1].text.contains("PRINTVL 2"));
        assert!(!output.sources[1].text.contains("PRINTVL 1"));
        assert!(output.diagnostics.is_empty());
    }

    #[test]
    fn recognizes_controls_with_trailing_comments() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\n[IF_DEBUG] ; debug only\nPRINTL debug\n[ELSE] ; otherwise\nPRINTL release\n[ENDIF] ; complete\nRETURN\n".into(),
            layer: 0,
        }];
        let debug = preprocess_sources(&sources, &[], true).unwrap();
        assert!(debug.sources[0].text.contains("PRINTL debug"));
        assert!(!debug.sources[0].text.contains("PRINTL release"));

        let release = preprocess_sources(&sources, &[], false).unwrap();
        assert!(!release.sources[0].text.contains("PRINTL debug"));
        assert!(release.sources[0].text.contains("PRINTL release"));
    }

    #[test]
    fn executes_debug_only_source_lines_only_in_debug_mode() {
        let sources = vec![ProgramSource {
            path: "ERB/MAIN.ERB".into(),
            text: "@MAIN\n;#;PRINTL debug\n[SKIPSTART]\n;#;PRINTL skipped\n;!;PRINTL forced\n[SKIPEND]\nRETURN\n".into(),
            layer: 0,
        }];
        let debug = preprocess_sources(&sources, &[], true).unwrap();
        assert!(debug.sources[0].text.contains("PRINTL debug"));
        assert!(!debug.sources[0].text.contains("PRINTL skipped"));
        assert!(!debug.sources[0].text.contains("PRINTL forced"));

        let release = preprocess_sources(&sources, &[], false).unwrap();
        assert!(!release.sources[0].text.contains("PRINTL debug"));
        assert!(!release.sources[0].text.contains("PRINTL skipped"));
        assert!(!release.sources[0].text.contains("PRINTL forced"));
    }

    #[test]
    fn rejects_function_like_macros_like_emuee() {
        let sources = vec![
            ProgramSource {
                path: "ERB/CONFIG.ERH".into(),
                text: "#DEFINE FUNC(X) X\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let errors = preprocess_sources(&sources, &[], false).expect_err("function macro");
        assert_eq!(errors[0].code, "E_MACRO_FUNCTION_UNSUPPORTED");
        assert_eq!(errors[0].span.line, 1);
    }

    #[test]
    fn rejects_duplicate_macro_names_case_insensitively() {
        let sources = vec![
            ProgramSource {
                path: "ERB/FIRST.ERH".into(),
                text: "#DEFINE VALUE 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SECOND.ERH".into(),
                text: "#DEFINE value 2\n".into(),
                layer: 0,
            },
        ];
        let errors = preprocess_sources(&sources, &[], false).expect_err("duplicate macro");
        assert_eq!(errors[0].code, "E_MACRO_DUPLICATE");
        assert_eq!(errors[0].span.source, 1);
        assert_eq!(errors[0].span.line, 1);
    }

    #[test]
    fn macro_names_follow_ignore_case_configuration() {
        let sources = vec![
            ProgramSource {
                path: "ERB/VALUES.ERH".into(),
                text: "#DEFINE Word 11\n#DEFINE WORD 22\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\nPRINTVL Word + WORD\n[IF Word]\nPRINTL enabled\n[ELSE]\nPRINTL disabled\n[ENDIF]\n[IF word]\nPRINTL wrong\n[ENDIF]\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let mut config = crate::ProjectConfig::default();
        config
            .runtime_values
            .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
        let output = super::preprocess_sources_with_config(&sources, &[], false, &config)
            .expect("case-sensitive macros");
        assert_eq!(output.macro_names, ["Word", "WORD"]);
        assert!(output.sources[1].text.contains("PRINTVL 11 + 22"));
        assert!(output.sources[1].text.contains("PRINTL enabled"));
        assert!(!output.sources[1].text.contains("PRINTL disabled"));
        assert!(!output.sources[1].text.contains("PRINTL wrong"));

        config
            .runtime_values
            .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(1));
        assert_eq!(
            super::preprocess_sources_with_config(&sources, &[], false, &config)
                .expect_err("case-insensitive duplicate macro")
                .first()
                .expect("duplicate diagnostic")
                .code,
            "E_MACRO_DUPLICATE"
        );
    }

    #[test]
    fn preprocessor_directive_names_follow_ignore_case() {
        let sources = vec![
            ProgramSource {
                path: "ERB/MACROS.ERH".into(),
                text: "#define WORD 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text:
                    "@MAIN\n[if WORD]\nPRINTL enabled\n[else]\nPRINTL disabled\n[endif]\nRETURN\n"
                        .into(),
                layer: 0,
            },
        ];
        let mut config = crate::ProjectConfig::default();
        config
            .runtime_values
            .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
        let sensitive = super::preprocess_sources_with_config(&sources, &[], false, &config)
            .expect("case-sensitive preprocessor directives");
        assert!(sensitive.sources[0].text.contains("#define WORD 1"));
        assert!(sensitive.sources[1].text.contains("[if WORD]"));

        config
            .runtime_values
            .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(1));
        let insensitive = super::preprocess_sources_with_config(&sources, &[], false, &config)
            .expect("case-insensitive preprocessor directives");
        assert_eq!(insensitive.macro_names, ["WORD"]);
        assert!(insensitive.sources[0].text.trim().is_empty());
        assert!(insensitive.sources[1].text.contains("PRINTL enabled"));
        assert!(!insensitive.sources[1].text.contains("PRINTL disabled"));
    }

    #[test]
    fn warns_for_identical_duplicate_macros() {
        let sources = vec![
            ProgramSource {
                path: "ERB/FIRST.ERH".into(),
                text: "#DEFINE VALUE 1\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/SECOND.ERH".into(),
                text: "#DEFINE value 1\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).expect("identical macro");
        assert_eq!(output.diagnostics.len(), 1);
        assert_eq!(output.diagnostics[0].code, "W_MACRO_DUPLICATE_IDENTICAL");
        assert_eq!(output.macro_names, ["VALUE"]);
    }

    #[test]
    fn rejects_builtin_and_system_variable_macro_names() {
        let sources = vec![ProgramSource {
            path: "ERB/CONFLICTS.ERH".into(),
            text: "#DEFINE PRINT 1\n#DEFINE RESULT 2\n".into(),
            layer: 0,
        }];
        let errors = preprocess_sources(&sources, &[], false).expect_err("reserved macro names");
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].code, "E_MACRO_BUILTIN_NAME");
        assert_eq!(errors[1].code, "E_MACRO_VARIABLE_NAME");
    }

    #[test]
    fn rejects_emuee_reserved_macro_names() {
        for name in [
            "IS",
            "TO",
            "INT",
            "STR",
            "REFFUNC",
            "STATIC",
            "DYNAMIC",
            "GLOBAL",
            "PRIVATE",
            "SAVEDATA",
            "CHARADATA",
            "REF",
            "__DEBUG__",
            "__SKIP__",
            "_",
        ] {
            let errors = preprocess_sources(
                &[ProgramSource {
                    path: "ERB/RESERVED.ERH".into(),
                    text: format!("#DEFINE {name} 1\n"),
                    layer: 0,
                }],
                &[],
                false,
            )
            .expect_err("reserved macro name");
            assert_eq!(errors[0].code, "E_MACRO_RESERVED_NAME", "{name}");
        }
    }

    #[test]
    fn selects_the_first_matching_elseif_branch() {
        let sources = vec![
            ProgramSource {
                path: "ERB/CONFIG.ERH".into(),
                text: "#DEFINE SECOND\n#DEFINE THIRD\n".into(),
                layer: 0,
            },
            ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n[IF FIRST]\nPRINTL branch1\n[ELSEIF SECOND]\nPRINTL branch2\n[ELSEIF THIRD]\nPRINTL branch3\n[ELSE]\nPRINTL fallback\n[ENDIF]\nRETURN\n".into(),
                layer: 0,
            },
        ];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(output.sources[1].text.contains("PRINTL branch2"));
        assert!(!output.sources[1].text.contains("PRINTL branch1"));
        assert!(!output.sources[1].text.contains("PRINTL branch3"));
        assert!(!output.sources[1].text.contains("PRINTL fallback"));
    }

    #[test]
    fn rejects_invalid_control_structure_with_source_spans() {
        for (text, code, line) in [
            ("@MAIN\n[IF]\nRETURN\n", "E_PP_ARGUMENT", 2),
            ("@MAIN\n[IFOO]\nRETURN\n", "E_PP_CONTROL_UNKNOWN", 2),
            (
                "@MAIN\n[IF MISSING]\n[SKIPSTART]\n[ENDIF]\n[SKIPEND]\nRETURN\n",
                "E_PP_ENDIF",
                4,
            ),
        ] {
            let errors = preprocess_sources(
                &[ProgramSource {
                    path: "ERB/MAIN.ERB".into(),
                    text: text.into(),
                    layer: 0,
                }],
                &[],
                false,
            )
            .expect_err(code);
            assert_eq!(errors[0].code, code);
            assert_eq!(errors[0].span.line, line);
        }
    }

    #[test]
    fn unmatched_skip_end_does_not_close_a_conditional_block() {
        let output = preprocess_sources(
            &[ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n[IF_DEBUG]\n[SKIPEND]\nPRINTL debug\n[ELSE]\nPRINTL release\n[ENDIF]\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("unmatched skip end is recoverable");
        assert!(output.sources[0].text.contains("PRINTL release"));
        assert!(!output.sources[0].text.contains("PRINTL debug"));
        assert_eq!(output.diagnostics[0].code, "W_PP_SKIPEND");
    }

    #[test]
    fn preserves_emuee_skip_recovery_as_warnings() {
        let output = preprocess_sources(
            &[ProgramSource {
                path: "ERB/MAIN.ERB".into(),
                text: "@MAIN\n[SKIPSTART]\nPRINTL hidden\n[SKIPSTART]\nPRINTL hidden too\n[SKIPEND]\n[SKIPEND]\nPRINTL visible\nRETURN\n".into(),
                layer: 0,
            }],
            &[],
            false,
        )
        .expect("EmuEE recovers from duplicate skip markers");
        assert!(!output.sources[0].text.contains("hidden"));
        assert!(output.sources[0].text.contains("PRINTL visible"));
        assert_eq!(output.diagnostics.len(), 2);
        assert_eq!(output.diagnostics[0].code, "W_PP_SKIP_NESTED");
        assert_eq!(output.diagnostics[0].span.line, 4);
        assert_eq!(output.diagnostics[1].code, "W_PP_SKIPEND");
        assert_eq!(output.diagnostics[1].span.line, 7);
    }

    #[test]
    fn only_consumes_exact_define_directives_in_headers() {
        let sources = vec![ProgramSource {
            path: "ERB/CONFIG.ERH".into(),
            text: "#DEFINED VALUE 7\n#DEFINE REAL 8\n".into(),
            layer: 0,
        }];
        let output = preprocess_sources(&sources, &[], false).unwrap();
        assert!(output.sources[0].text.contains("#DEFINED VALUE 7"));
        assert!(!output.sources[0].text.contains("#DEFINE REAL 8"));
        assert_eq!(output.macro_names, ["REAL"]);
    }
}
