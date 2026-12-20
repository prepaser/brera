use std::{borrow::Cow, collections::HashMap};

use brera_core::{
    BundleVariable, CharacterTemplate, EastAsianLanguage, ExtendedDataConfig, IndexName,
    InitialValue, PROJECT_GAMEBASE_FIELDS, PROJECT_VARIABLE_SIZE_RELATIONS, ProjectConfig,
    ProjectGameBaseFieldKind, ProjectVariableSizeRelationKind, SourceRename,
};

const EMUEE_COMPAT_VERSION: [u32; 4] = [1, 824, 0, 0];
const MAX_PROJECT_RECORDS: usize = 1_000_000;
const MAX_PROJECT_GENERATED_OBJECTS: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFile {
    pub path: String,
    pub text: String,
    pub layer: i32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectWarning {
    pub path: String,
    pub line: usize,
    pub message: String,
}

pub fn prepare(
    bundle: brera_core::ProgramBundle,
    files: Vec<ProjectFile>,
) -> Result<brera_core::ProgramBundle, String> {
    prepare_with_warnings(bundle, files).map(|(bundle, _)| bundle)
}

pub fn prepare_config(
    mut bundle: brera_core::ProgramBundle,
    mut files: Vec<ProjectFile>,
) -> Result<brera_core::ProgramBundle, String> {
    sort_project_files(&mut files, false);
    let explicit_config = bundle.project_config.take();
    bundle.project_config = Some(resolve_project_config(explicit_config, &files)?);
    Ok(bundle)
}

pub fn prepare_with_warnings(
    mut bundle: brera_core::ProgramBundle,
    mut files: Vec<ProjectFile>,
) -> Result<(brera_core::ProgramBundle, Vec<ProjectWarning>), String> {
    sort_project_files(&mut files, false);
    validate_project_capacity(&files)?;
    let mut explicit_config = bundle.project_config.take();
    let mut project_config = None;
    let mut use_rename = false;
    let mut use_erd = false;
    let mut names = HashMap::new();
    let mut warnings = Vec::new();
    use brera_core::ProjectLoadPhase as Phase;
    for phase in brera_core::PROJECT_LOAD_PHASES {
        match phase.phase {
            Phase::Validate => {
                for file in &files {
                    warnings.extend(csv_warnings(&file.path, &file.text));
                    match brera_core::project_data_format(&file.path).map(|format| format.id) {
                        Some("gamebase") => validate_gamebase(&file.path, &file.text)?,
                        Some("variable-size") => validate_variable_sizes(&file.path, &file.text)?,
                        _ => {}
                    }
                }
            }
            Phase::Config => {
                project_config = Some(resolve_project_config(explicit_config.take(), &files)?);
                if project_config
                    .as_ref()
                    .is_some_and(|config| config.runtime_flag("SortWithFilename"))
                {
                    sort_project_files(&mut files, true);
                }
            }
            Phase::Replace => {
                bundle.project_config = Some(project_config.take().expect("config phase"));
                let config = bundle.project_config.as_ref().expect("project config");
                use_rename = config.use_rename;
                use_erd = config.use_erd;
            }
            Phase::Metadata => {
                let imported_gamebase_version_defined = files
                    .iter()
                    .filter(|file| project_format_is(&file.path, "gamebase"))
                    .map(|file| gamebase_version_defined(&file.text))
                    .next_back();
                let incoming_gamebase_version_defined = bundle.gamebase_version_defined;
                let config = bundle.project_config.as_ref().expect("project config");
                let incoming_gamebase_version = bundle.initial_variables.iter().any(|entry| {
                    config.variable_name_key(&entry.name) == "GAMEBASE_VERSION"
                        && entry.indices.is_empty()
                        && matches!(entry.value.as_ref(), Some(InitialValue::Int(_)))
                });
                let mut initial_variables = files
                    .iter()
                    .flat_map(|file| metadata(&file.path, &file.text))
                    .collect::<Vec<_>>();
                initial_variables.append(&mut bundle.initial_variables);
                bundle.initial_variables = initial_variables;
                names = name_indices(&bundle.initial_variables);
                bundle.gamebase_version_defined = if incoming_gamebase_version {
                    incoming_gamebase_version_defined
                } else {
                    imported_gamebase_version_defined.unwrap_or(incoming_gamebase_version_defined)
                };
            }
            Phase::Aliases => {
                for file in &files {
                    apply_aliases(&file.path, &file.text, &mut names);
                }
            }
            Phase::Indices => {
                let mut index_names = script_index_names(&names);
                if use_erd {
                    index_names.extend(
                        files
                            .iter()
                            .flat_map(|file| erd_index_names(&file.path, &file.text)),
                    );
                }
                index_names.append(&mut bundle.index_names);
                bundle.index_names = index_names;
            }
            Phase::ExtendedData => {
                let mut config = std::mem::take(&mut bundle.extended_data);
                for file in &files {
                    config.merge(extended_data(&file.path, &file.text));
                }
                bundle.extended_data = config;
            }
            Phase::Characters => {
                let mut candidates =
                    std::collections::BTreeMap::<_, (i32, usize, CharacterTemplate)>::new();
                let ignore_case = bundle
                    .project_config
                    .as_ref()
                    .expect("project config")
                    .runtime_flag("IgnoreCase");
                let mut order = 0;
                for file in &files {
                    for template in
                        character_templates_with_case(&file.path, &file.text, &names, ignore_case)
                    {
                        let key = (template.no, template.special, template.csv_no);
                        if candidates
                            .get(&key)
                            .is_none_or(|(layer, _, _)| file.layer > *layer)
                        {
                            candidates.insert(key, (file.layer, order, template));
                        }
                        order += 1;
                    }
                }
                let mut highest_layers = std::collections::BTreeMap::<_, i32>::new();
                for ((no, special, _), (layer, _, _)) in &candidates {
                    highest_layers
                        .entry((*no, *special))
                        .and_modify(|current| *current = (*current).max(*layer))
                        .or_insert(*layer);
                }
                candidates.retain(|(no, special, _), (layer, _, _)| {
                    highest_layers[&(*no, *special)] == *layer
                });
                let mut candidates = candidates.into_values().collect::<Vec<_>>();
                candidates.sort_by_key(|(_, order, _)| *order);
                let mut templates = candidates
                    .into_iter()
                    .map(|(_, _, template)| template)
                    .collect::<Vec<_>>();
                for template in std::mem::take(&mut bundle.character_templates) {
                    let logical_key = (template.no, template.special);
                    templates.retain(|value| (value.no, value.special) != logical_key);
                    templates.push(template);
                }
                let mut numbers = std::collections::HashSet::new();
                let mut csv_numbers = std::collections::HashSet::new();
                if templates.iter().all(|template| {
                    numbers.insert(template.no) && csv_numbers.insert(template.csv_no)
                }) {
                    templates
                        .sort_by_key(|template| (template.no, template.special, template.csv_no));
                }
                bundle.character_templates = templates;
            }
            Phase::Renames => {
                let mut values = if use_rename {
                    files
                        .iter()
                        .flat_map(|file| renames(&file.path, &file.text))
                        .map(|rename| (rename.key.clone(), rename))
                        .collect::<std::collections::BTreeMap<_, _>>()
                } else {
                    std::collections::BTreeMap::new()
                };
                for rename in std::mem::take(&mut bundle.renames) {
                    values.insert(rename.key.clone(), rename);
                }
                bundle.renames = values.into_values().collect();
            }
        }
    }
    let (translations, translation_warnings) = crate::translation::load_with_layers(
        files
            .iter()
            .map(|file| (file.path.as_str(), file.text.as_str(), file.layer)),
    )?;
    crate::translation::apply_character_templates(&mut bundle.character_templates, &translations);
    apply_compatibility_character_defaults(&mut bundle);
    bundle.translations = translations;
    warnings.extend(
        translation_warnings
            .into_iter()
            .map(|warning| ProjectWarning {
                path: warning.path,
                line: warning.line,
                message: warning.message,
            }),
    );
    Ok((bundle, warnings))
}

fn sort_project_files(files: &mut [ProjectFile], sort_with_filename: bool) {
    files.sort_by(|left, right| {
        left.layer
            .cmp(&right.layer)
            .then_with(|| left.path.to_lowercase().cmp(&right.path.to_lowercase()))
            .then_with(|| {
                if sort_with_filename {
                    left.path.cmp(&right.path)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
}

pub fn select_config_files(
    files: &[ProjectFile],
) -> Result<Vec<(&'static brera_core::ProjectConfigLayerSpec, &ProjectFile)>, String> {
    let config_files = files
        .iter()
        .filter_map(|file| {
            brera_core::project_config_layer(&normalize_project_path(&file.path))
                .map(|layer| (layer, file))
        })
        .collect::<Vec<_>>();
    let mut selected = Vec::new();
    for layer in brera_core::PROJECT_CONFIG_LAYERS {
        let mut source_layers = config_files
            .iter()
            .filter(|(candidate, _)| candidate.rank == layer.rank)
            .map(|(_, file)| file.layer)
            .collect::<Vec<_>>();
        source_layers.sort_unstable();
        source_layers.dedup();
        for source_layer in source_layers {
            let candidates = config_files
                .iter()
                .filter(|(candidate, file)| {
                    candidate.rank == layer.rank && file.layer == source_layer
                })
                .map(|(_, file)| *file)
                .collect::<Vec<_>>();
            if let Some(file) = select_config_alias(layer.path, source_layer, &candidates)? {
                selected.push((layer, file));
                continue;
            }
            if let Some(path) = layer.fallback_path
                && let Some(file) = select_config_alias(path, source_layer, &candidates)?
            {
                selected.push((layer, file));
            }
        }
    }
    selected.sort_by(|(left_layer, left), (right_layer, right)| {
        left_layer
            .rank
            .cmp(&right_layer.rank)
            .then_with(|| left.layer.cmp(&right.layer))
            .then_with(|| {
                normalize_project_path(&left.path).cmp(&normalize_project_path(&right.path))
            })
    });
    Ok(selected)
}

fn resolve_project_config(
    explicit_config: Option<ProjectConfig>,
    files: &[ProjectFile],
) -> Result<ProjectConfig, String> {
    let mut project_config = ProjectConfig::default();
    let selected = select_config_files(files)?;
    for (layer, file) in selected {
        match layer.parser {
            brera_core::ProjectConfigLayerParser::Config => {
                apply_config(&file.text, &mut project_config);
            }
            brera_core::ProjectConfigLayerParser::Debug => {
                apply_debug_config(&file.text, &mut project_config);
            }
        }
    }
    if project_config.use_replace {
        for file in files {
            apply_replace(&file.path, &file.text, &mut project_config);
        }
    }
    Ok(explicit_config.unwrap_or(project_config))
}

fn normalize_project_path(path: &str) -> String {
    path.replace('\\', "/")
}

fn select_config_alias<'a>(
    expected: &str,
    source_layer: i32,
    files: &[&'a ProjectFile],
) -> Result<Option<&'a ProjectFile>, String> {
    let matches = files
        .iter()
        .copied()
        .filter(|file| normalize_project_path(&file.path).eq_ignore_ascii_case(expected))
        .collect::<Vec<_>>();
    let exact = matches
        .iter()
        .copied()
        .filter(|file| normalize_project_path(&file.path) == expected)
        .collect::<Vec<_>>();
    let selected = if exact.is_empty() { matches } else { exact };
    match selected.as_slice() {
        [] => Ok(None),
        [file] => Ok(Some(*file)),
        _ => Err(ambiguous_config_aliases(
            expected,
            source_layer,
            selected.iter().map(|file| file.path.as_str()),
        )),
    }
}

fn ambiguous_config_aliases<'a>(
    expected: &str,
    source_layer: i32,
    paths: impl Iterator<Item = &'a str>,
) -> String {
    let mut paths = paths.collect::<Vec<_>>();
    paths.sort_unstable();
    format!(
        "ambiguous runtime config aliases for {expected} at source layer {source_layer}: {}",
        paths.join(", ")
    )
}

fn csv_warnings(path: &str, source: &str) -> Vec<ProjectWarning> {
    let Some(format) = brera_core::project_data_format(path).map(|format| format.id) else {
        return Vec::new();
    };
    if !matches!(
        format,
        "variable-size"
            | "exp-level"
            | "name-table"
            | "character-template"
            | "extended-data"
            | "alias-table"
            | "erd-index"
    ) {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    stream_csv_rows(source, true, |row| {
        if let Err(error) = row {
            warnings.push(ProjectWarning {
                path: path.into(),
                line: error.line,
                message: format!("malformed CSV row: {}", error.message),
            });
        }
        true
    });
    warnings
}

fn unclosed_csv_quote_line(source: &str) -> Option<usize> {
    let mut quoted = false;
    let mut quote_line = 1;
    let mut line = 1;
    let mut record_start = true;
    let mut field_start = true;
    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !quoted && record_start && bytes[index] == b';' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            if index < bytes.len() {
                line += 1;
                index += 1;
            }
            record_start = true;
            field_start = true;
            continue;
        }
        if quoted {
            match bytes[index] {
                b'\n' => line += 1,
                b'"' if bytes.get(index + 1) == Some(&b'"') => index += 1,
                b'"' => {
                    quoted = false;
                    field_start = false;
                }
                _ => {}
            }
            index += 1;
            continue;
        }
        match bytes[index] {
            b'"' if field_start => {
                quoted = true;
                quote_line = line;
                field_start = false;
                record_start = false;
            }
            b',' => {
                field_start = true;
                record_start = false;
            }
            b'\n' => {
                line += 1;
                record_start = true;
                field_start = true;
            }
            _ => {
                record_start = false;
                field_start = false;
            }
        }
        index += 1;
    }
    quoted.then_some(quote_line)
}

fn gamebase_row(raw: &str) -> Option<(&str, &str)> {
    let line = raw.trim_start_matches('\u{feff}').trim_start();
    if line.starts_with(';') {
        return None;
    }
    let (label, value) = line.split_once(',')?;
    Some((label.trim(), value.split(',').next().unwrap_or_default()))
}

pub fn validate_gamebase(path: &str, source: &str) -> Result<(), String> {
    let runtime_label = PROJECT_GAMEBASE_FIELDS
        .iter()
        .find(|field| field.kind == ProjectGameBaseFieldKind::RuntimeVersion)
        .map(|field| field.label)
        .expect("runtime version GameBase field");
    for (line, raw) in normalized_source(source).lines().enumerate() {
        let value = gamebase_row(raw)
            .filter(|(key, _)| *key == runtime_label)
            .map(|(_, value)| value.trim());
        let Some(value) = value else {
            continue;
        };
        let Some(required) = parse_version(value) else {
            continue;
        };
        if required > EMUEE_COMPAT_VERSION {
            return Err(format!(
                "{path}:{}:1 [E_GAMEBASE_RUNTIME_VERSION] project requires Emuera {value}, but the emuee profile targets 1.824.0.0",
                line + 1
            ));
        }
    }
    Ok(())
}

pub fn validate_variable_sizes(path: &str, source: &str) -> Result<(), String> {
    let settings = parse_variable_size_settings(source);
    let main = settings.get("CDFLAG");
    let first = settings.get("CDFLAGNAME1");
    let second = settings.get("CDFLAGNAME2");
    if main.is_none() && first.is_none() && second.is_none() {
        return Ok(());
    }
    let expected = [
        setting_length(first, default_length("CDFLAGNAME1")),
        setting_length(second, default_length("CDFLAGNAME2")),
    ];
    let line = variable_size_line(source, &["CDFLAG", "CDFLAGNAME1", "CDFLAGNAME2"]);
    if main.is_none() {
        if u64::from(expected[0]) * u64::from(expected[1]) > 1_000_000 {
            return Err(format!(
                "{path}:{line}:1 [E_VARIABLE_SIZE_CDFLAG_LIMIT] CDFLAG dimensions exceed 1,000,000 elements"
            ));
        }
        return Ok(());
    }
    if first.is_none() && second.is_none() {
        return Ok(());
    }
    let matches = match main {
        Some(SizeSetting::Dimensions(dimensions)) => dimensions.as_slice() == expected,
        Some(SizeSetting::Forbidden) => expected == [0, 0],
        None => true,
    };
    if matches {
        return Ok(());
    }
    Err(format!(
        "{path}:{line}:1 [E_VARIABLE_SIZE_CDFLAG] CDFLAG dimensions must exactly match CDFLAGNAME1 and CDFLAGNAME2"
    ))
}

fn variable_size_line(source: &str, names: &[&str]) -> usize {
    normalized_source(source)
        .lines()
        .enumerate()
        .find_map(|(line, raw)| {
            let name = raw.trim_start_matches('\u{feff}').split_once(',')?.0.trim();
            names
                .iter()
                .any(|candidate| name.eq_ignore_ascii_case(candidate))
                .then_some(line + 1)
        })
        .unwrap_or(1)
}

fn parse_version(value: &str) -> Option<[u32; 4]> {
    let parts = value
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    parts.try_into().ok()
}

pub fn metadata(path: &str, source: &str) -> Vec<BundleVariable> {
    let stem = file_stem(path);
    match brera_core::project_data_format(path).map(|format| format.id) {
        Some("gamebase") => gamebase(source),
        Some("variable-size") => variable_sizes(source),
        Some("exp-level") => numeric_values("EXPLV", source),
        Some("name-table") => {
            brera_core::project_name_table(&stem).map_or_else(Vec::new, |spec| names(spec, source))
        }
        _ => Vec::new(),
    }
}

pub fn extended_data(path: &str, source: &str) -> ExtendedDataConfig {
    if !project_format_is(path, "extended-data") {
        return ExtendedDataConfig::default();
    }
    let mut config = ExtendedDataConfig::default();
    visit_rows(source, |row| {
        let Some(kind) = row.get(0).map(|value| value.trim()) else {
            return true;
        };
        let Some(spec) = brera_core::project_extended_data_key(kind) else {
            return true;
        };
        use brera_core::{
            ProjectExtendedDataResource as Resource, ProjectExtendedDataScope as Scope,
        };
        let target = match (spec.scope, spec.resource) {
            (Scope::Save, Resource::Map) => &mut config.save_maps,
            (Scope::Global, Resource::Map) => &mut config.global_maps,
            (Scope::Static, Resource::Map) => &mut config.static_maps,
            (Scope::Save, Resource::Xml) => &mut config.save_xmls,
            (Scope::Global, Resource::Xml) => &mut config.global_xmls,
            (Scope::Static, Resource::Xml) => &mut config.static_xmls,
            (Scope::Save, Resource::DataTable) => &mut config.save_data_tables,
            (Scope::Global, Resource::DataTable) => &mut config.global_data_tables,
            (Scope::Static, Resource::DataTable) => &mut config.static_data_tables,
        };
        for name in row
            .iter()
            .skip(1)
            .map(|value| value.trim())
            .filter(|name| !name.is_empty())
        {
            if !target.iter().any(|value| value == name) {
                target.push(name.to_owned());
            }
        }
        true
    });
    config
}

pub fn name_indices(variables: &[BundleVariable]) -> HashMap<String, HashMap<String, i64>> {
    let mut final_values = HashMap::<String, std::collections::BTreeMap<i64, String>>::new();
    for variable in variables {
        let (Some(index), Some(InitialValue::String(value))) =
            (variable.indices.first(), variable.value.as_ref())
        else {
            continue;
        };
        if variable.name.ends_with("NAME")
            || brera_core::PROJECT_NAME_TABLES
                .iter()
                .any(|table| table.name_variable == Some(variable.name.as_str()))
        {
            final_values
                .entry(variable.name.to_uppercase())
                .or_default()
                .insert(*index, value.clone());
        }
    }
    let mut tables = HashMap::<String, HashMap<String, i64>>::new();
    for (table_name, values) in final_values {
        let table = tables.entry(table_name).or_default();
        for (index, value) in values {
            if !value.is_empty() {
                table.entry(value).or_insert(index);
            }
        }
    }
    tables
}

fn apply_compatibility_character_defaults(bundle: &mut brera_core::ProgramBundle) {
    if !bundle
        .project_config
        .as_ref()
        .is_some_and(|config| config.runtime_flag("CompatiCALLNAME"))
    {
        return;
    }
    for template in &mut bundle.character_templates {
        let name = template
            .values
            .iter()
            .rev()
            .find(|value| value.name.eq_ignore_ascii_case("NAME") && value.indices.is_empty())
            .and_then(|value| match value.value.as_ref() {
                Some(InitialValue::String(name)) => Some(name.clone()),
                _ => None,
            });
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            continue;
        };
        match template.values.iter().rposition(|value| {
            value.name.eq_ignore_ascii_case("CALLNAME") && value.indices.is_empty()
        }) {
            Some(index)
                if template.values[index].value.as_ref().is_none_or(
                    |value| matches!(value, InitialValue::String(value) if value.is_empty()),
                ) =>
            {
                template.values[index].value = Some(InitialValue::String(name));
            }
            None => template.values.push(string("CALLNAME", &name)),
            _ => {}
        }
    }
}

pub fn apply_aliases(path: &str, source: &str, tables: &mut HashMap<String, HashMap<String, i64>>) {
    if !project_format_is(path, "alias-table") {
        return;
    }
    let stem = file_stem(path);
    let Some(variable) = brera_core::project_name_table(&stem).and_then(|spec| spec.name_variable)
    else {
        return;
    };
    let table = tables.entry(variable.into()).or_default();
    visit_rows(source, |row| {
        let Some(index) = row
            .get(0)
            .and_then(|value| value.trim().parse::<i64>().ok())
            .filter(|value| *value >= 0)
        else {
            return true;
        };
        let Some(alias) = row
            .get(1)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        else {
            return true;
        };
        table.entry(alias.into()).or_insert(index);
        true
    });
}

pub fn script_index_names(tables: &HashMap<String, HashMap<String, i64>>) -> Vec<IndexName> {
    let mut output = Vec::new();
    for spec in brera_core::PROJECT_NAME_TABLES {
        let Some(table_name) = spec.name_variable else {
            continue;
        };
        let Some(entries) = tables.get(table_name) else {
            continue;
        };
        let mut entries = entries.iter().collect::<Vec<_>>();
        entries.sort_by(|(left_name, left_index), (right_name, right_index)| {
            left_index
                .cmp(right_index)
                .then_with(|| left_name.cmp(right_name))
        });
        for target in spec.targets {
            output.extend(entries.iter().map(|(name, index)| IndexName {
                variable: target.variable.into(),
                dimension: target.dimension,
                name: (*name).clone(),
                index: **index,
                source: format!("{}.csv", spec.stem.to_ascii_lowercase()),
            }));
        }
    }
    output
}

pub fn erd_index_names(path: &str, source: &str) -> Vec<IndexName> {
    if !project_format_is(path, "erd-index") {
        return Vec::new();
    }
    let stem = file_stem(path);
    let (variable, dimension) = stem.rsplit_once('@').map_or((&*stem, 0), |(name, suffix)| {
        (
            name,
            suffix
                .parse::<u32>()
                .ok()
                .and_then(|value| value.checked_sub(1))
                .unwrap_or(0),
        )
    });
    let mut output = Vec::new();
    visit_rows(source, |row| {
        if let (Some(index), Some(name)) = (
            row.get(0)
                .and_then(|value| value.trim().parse::<i64>().ok()),
            row.get(1).map(|value| value.trim()),
        ) && index >= 0
            && !name.is_empty()
        {
            output.push(IndexName {
                variable: variable.into(),
                dimension,
                name: name.into(),
                index,
                source: path.into(),
            });
        }
        true
    });
    output
}

pub fn character_templates(
    path: &str,
    source: &str,
    names: &HashMap<String, HashMap<String, i64>>,
) -> Vec<CharacterTemplate> {
    character_templates_with_case(path, source, names, true)
}

fn character_templates_with_case(
    path: &str,
    source: &str,
    names: &HashMap<String, HashMap<String, i64>>,
    ignore_case: bool,
) -> Vec<CharacterTemplate> {
    let stem = file_stem(path);
    if !project_format_is(path, "character-template") {
        return Vec::new();
    }
    let csv_no = stem
        .strip_prefix("CHARA")
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    let mut templates = Vec::new();
    let mut current = None;
    visit_rows(source, |row| {
        let Some(raw_keyword) = row.get(0).map(|value| value.trim()) else {
            return true;
        };
        let keyword = raw_keyword.to_uppercase();
        match keyword.as_str() {
            "NO" | "番号" => {
                if !ignore_case && !matches!(raw_keyword, "NO" | "番号") {
                    return true;
                }
                if let Some(template) = current.take() {
                    templates.push(template);
                }
                if let Some(no) = row.get(1).and_then(|value| value.trim().parse().ok()) {
                    current = Some(CharacterTemplate {
                        no,
                        csv_no,
                        special: false,
                        values: Vec::new(),
                    });
                }
            }
            "ENDCHR" | "ENDCHAR" => {
                if let Some(template) = current.take() {
                    templates.push(template);
                }
            }
            _ => {
                let Some(template) = current.as_mut() else {
                    return true;
                };
                let Some(field) = brera_core::project_character_field(&keyword) else {
                    return true;
                };
                if field.kind == brera_core::ProjectCharacterFieldKind::Ignored {
                    return true;
                }
                let Some(variable) = field.variable else {
                    return true;
                };
                if field.kind == brera_core::ProjectCharacterFieldKind::String {
                    if let Some(value) = row.get(1) {
                        template.values.push(string(variable, value));
                    }
                    return true;
                }
                let Some(index) = row
                    .get(1)
                    .and_then(|value| resolve_index(value, field.index_table, names))
                else {
                    return true;
                };
                if field.kind == brera_core::ProjectCharacterFieldKind::StringArray {
                    if let Some(value) = row.get(2) {
                        template.values.push(indexed_string(variable, index, value));
                    }
                } else {
                    let value = row.get(2).and_then(parse_character_integer).unwrap_or(1);
                    template.values.push(indexed_int(variable, index, value));
                }
            }
        }
        true
    });
    if let Some(template) = current {
        templates.push(template);
    }
    for template in &mut templates {
        template.special = template
            .values
            .iter()
            .rev()
            .find(|value| value.name == "CFLAG" && value.indices == [0])
            .is_some_and(
                |value| matches!(value.value, Some(InitialValue::Int(value)) if value != 0),
            );
    }
    templates
}

fn parse_character_integer(value: &str) -> Option<i64> {
    let value = value
        .split_once(';')
        .map_or(value, |(value, _)| value)
        .trim();
    let bytes = value.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let radix = match bytes.get(end..end + 2) {
        Some(b"0x" | b"0X") => 16,
        Some(b"0b" | b"0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        end += 2;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
    }
    let digits = end;
    while bytes.get(end).is_some_and(|byte| match radix {
        16 => byte.is_ascii_hexdigit(),
        2 => matches!(byte, b'0' | b'1'),
        _ => byte.is_ascii_digit(),
    }) {
        end += 1;
    }
    if end == digits {
        return None;
    }
    let exponent = end;
    if bytes.get(end).is_some_and(|byte| match radix {
        16 => matches!(byte, b'p' | b'P'),
        _ => matches!(byte, b'e' | b'E' | b'p' | b'P'),
    }) {
        end += 1;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let digits = end;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == digits {
            end = exponent;
        }
    }
    parse_character_integer_literal(&value[..end])
}

fn parse_character_integer_literal(value: &str) -> Option<i64> {
    let (negative, literal) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    if !is_character_integer_literal(value) {
        return None;
    }
    let radix = literal.starts_with("0x")
        || literal.starts_with("0X")
        || literal.starts_with("0b")
        || literal.starts_with("0B");
    let internal_negative = radix && literal.as_bytes().get(2) == Some(&b'-');
    let parser_input = if internal_negative {
        let mut normalized = literal.as_bytes().to_vec();
        normalized[2] = b'+';
        String::from_utf8(normalized).ok()?
    } else if radix {
        literal.to_owned()
    } else {
        value.to_owned()
    };
    let value = brera_core::evaluate_pure_builtin(
        brera_core::builtin_id::TOINT,
        &[brera_core::Value::string(parser_input)],
    )
    .ok()?
    .and_then(|value| match value {
        brera_core::Value::Int(value) => Some(value),
        _ => None,
    })?;
    Some(if radix && (negative ^ internal_negative) {
        value.wrapping_neg()
    } else {
        value
    })
}

fn is_character_integer_literal(value: &str) -> bool {
    if value.is_empty() || !value.is_ascii() || value.contains('.') {
        return false;
    }
    let literal = match value.as_bytes().first() {
        Some(b'+' | b'-') => &value[1..],
        _ => value,
    };
    let radix = literal.starts_with("0x")
        || literal.starts_with("0X")
        || literal.starts_with("0b")
        || literal.starts_with("0B");
    let mut check = if radix {
        literal.as_bytes().to_vec()
    } else {
        value.as_bytes().to_vec()
    };
    if radix && matches!(check.get(2), Some(b'+' | b'-')) {
        check.remove(2);
    }
    let hexadecimal = check.starts_with(b"0x") || check.starts_with(b"0X");
    let exponent = check.iter().position(|byte| {
        if hexadecimal {
            matches!(*byte, b'p' | b'P')
        } else {
            matches!(*byte, b'e' | b'E' | b'p' | b'P')
        }
    });
    if let Some(exponent) = exponent
        && matches!(check.get(exponent + 1), Some(b'+' | b'-'))
    {
        check.remove(exponent + 1);
    }
    let check = String::from_utf8(check).ok();
    matches!(
        check.and_then(|check| brera_core::evaluate_pure_builtin(
            brera_core::builtin_id::ISNUMERIC,
            &[brera_core::Value::string(check)],
        )
        .ok()
        .flatten()),
        Some(brera_core::Value::Int(value)) if value != 0
    )
}

fn resolve_index(
    value: &str,
    table: Option<&str>,
    names: &HashMap<String, HashMap<String, i64>>,
) -> Option<i64> {
    parse_character_integer(value).or_else(|| {
        table
            .and_then(|table| names.get(table))
            .and_then(|indices| indices.get(value))
            .copied()
    })
}

pub fn apply_replace(path: &str, source: &str, config: &mut ProjectConfig) {
    if !project_format_is(path, "replace") {
        return;
    }
    for raw in normalized_source(source).lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let Some(separator) = line
            .char_indices()
            .find(|(_, value)| matches!(value, ',' | ':'))
            .map(|(index, _)| index)
        else {
            continue;
        };
        let key = line[..separator].trim();
        let value = line[separator + 1..].trim();
        if value.is_empty() {
            continue;
        }
        assign_runtime_config(key, value, "replace", config);
    }
}

pub fn apply_config(source: &str, config: &mut ProjectConfig) {
    for raw in normalized_source(source).lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        assign_runtime_config(key, value, "config", config);
    }
}

pub fn apply_debug_config(source: &str, config: &mut ProjectConfig) {
    for raw in normalized_source(source).lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        assign_runtime_config(key.trim(), value.trim(), "debug", config);
    }
}

fn assign_runtime_config(key: &str, value: &str, source: &str, config: &mut ProjectConfig) {
    let Some(spec) = brera_core::project_config_spec(key) else {
        return;
    };
    if !source.is_empty() && spec.source != source {
        return;
    }
    let parsed = match spec.kind {
        brera_core::ProjectConfigKind::Boolean => {
            parse_bool(value).map(|value| brera_core::ProjectConfigValue::Int(i64::from(value)))
        }
        brera_core::ProjectConfigKind::Integer => {
            parse_config_integer(spec.code, value).map(brera_core::ProjectConfigValue::Int)
        }
        brera_core::ProjectConfigKind::Color => parse_color(value)
            .map(i64::from)
            .map(brera_core::ProjectConfigValue::Int),
        brera_core::ProjectConfigKind::String => {
            Some(brera_core::ProjectConfigValue::String(value.into()))
        }
        brera_core::ProjectConfigKind::Enum => {
            let value = value.to_ascii_uppercase();
            let value = if spec.code == "useLanguage" {
                match value.parse::<i32>() {
                    Ok(0) => "JAPANESE".into(),
                    Ok(1) => "KOREAN".into(),
                    Ok(2) => "CHINESE_HANS".into(),
                    Ok(3) => "CHINESE_HANT".into(),
                    _ => value,
                }
            } else {
                value
            };
            valid_enum_value(spec.code, &value)
                .then_some(brera_core::ProjectConfigValue::String(value))
        }
        brera_core::ProjectConfigKind::StringList => {
            let values = value
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>();
            (!values.is_empty()).then(|| brera_core::ProjectConfigValue::String(values.join(",")))
        }
        brera_core::ProjectConfigKind::IntegerList => value
            .split('/')
            .map(str::trim)
            .map(str::parse::<i64>)
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .filter(|values| !values.is_empty())
            .map(|values| {
                brera_core::ProjectConfigValue::String(
                    values
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                )
            }),
    };
    if let Some(value) = parsed {
        sync_project_config(spec.code, &value, config);
        let runtime_code = match spec.code {
            "CompatiDRAWLINE" => "CompatiLinefeedAs1739",
            code => code,
        };
        if typed_project_config(spec.code) {
            config.runtime_values.remove(spec.code);
        } else {
            config.runtime_values.insert(runtime_code.into(), value);
        }
    }
}

fn valid_enum_value(code: &str, value: &str) -> bool {
    match code {
        "TextDrawingMode" => matches!(value, "GRAPHICS" | "TEXTRENDERER" | "WINAPI"),
        "ReduceArgumentOnLoad" => matches!(value, "YES" | "ONCE" | "NO"),
        "FunctionNotFoundWarning" | "FunctionNotCalledWarning" => {
            matches!(value, "IGNORE" | "LATER" | "ONCE" | "DISPLAY")
        }
        "EditorType" => matches!(value, "SAKURA" | "TERAPAD" | "EMEDITOR" | "USER_SETTING"),
        "useLanguage" => matches!(
            value,
            "JAPANESE" | "KOREAN" | "CHINESE_HANS" | "CHINESE_HANT"
        ),
        _ => false,
    }
}

fn typed_project_config(code: &str) -> bool {
    matches!(
        code,
        "ForeColor"
            | "BackColor"
            | "FocusColor"
            | "FontName"
            | "UseRenameFile"
            | "UseReplaceFile"
            | "CompatiSPChara"
            | "UseERD"
            | "VarsizeDimConfig"
            | "SaveDataNos"
            | "AutoSave"
            | "UseSaveFolder"
            | "SystemSaveInBinary"
            | "SystemSaveInUTF8"
            | "ValidExtension"
            | "PrintCPerLine"
            | "PrintCLength"
            | "ForbidUpdateCheck"
            | "AllowLongInputByMouse"
            | "UseLazyLoading"
            | "MoneyLabel"
            | "MoneyFirst"
            | "LoadLabel"
            | "DrawLineString"
            | "BarChar1"
            | "BarChar2"
            | "TimeupLabel"
            | "MaxShopItem"
            | "TitleMenuString0"
            | "TitleMenuString1"
            | "ComAbleDefault"
            | "ExpLvDef"
            | "PalamLvDef"
            | "pbandDef"
            | "RelationDef"
            | "StainDefault"
            | "useLanguage"
    )
}

fn sync_project_config(
    code: &str,
    value: &brera_core::ProjectConfigValue,
    config: &mut ProjectConfig,
) {
    let int = || match value {
        brera_core::ProjectConfigValue::Int(value) => Some(*value),
        brera_core::ProjectConfigValue::String(_) => None,
    };
    let string = || match value {
        brera_core::ProjectConfigValue::String(value) => Some(value.as_str()),
        brera_core::ProjectConfigValue::Int(_) => None,
    };
    let boolean = || int().map(|value| value != 0);
    match code {
        "ForeColor" => config.foreground_color = int().unwrap_or_default() as u32,
        "BackColor" => config.background_color = int().unwrap_or_default() as u32,
        "FocusColor" => config.focus_color = int().unwrap_or_default() as u32,
        "FontName" => config.font_name = string().unwrap_or_default().into(),
        "UseRenameFile" => config.use_rename = boolean().unwrap_or_default(),
        "UseReplaceFile" => config.use_replace = boolean().unwrap_or_default(),
        "CompatiSPChara" => config.sp_characters = boolean().unwrap_or_default(),
        "UseERD" => config.use_erd = boolean().unwrap_or_default(),
        "VarsizeDimConfig" => config.varsize_erd = boolean().unwrap_or_default(),
        "SaveDataNos" => config.save_data_count = int().unwrap_or_default().clamp(20, 80),
        "AutoSave" => config.auto_save = boolean().unwrap_or_default(),
        "UseSaveFolder" => config.use_save_folder = boolean().unwrap_or_default(),
        "SystemSaveInBinary" => config.system_save_in_binary = boolean().unwrap_or_default(),
        "SystemSaveInUTF8" => config.system_save_in_utf8 = boolean().unwrap_or_default(),
        "ValidExtension" => {
            config.valid_extensions = string()
                .unwrap_or_default()
                .split(',')
                .map(str::to_owned)
                .collect();
        }
        "PrintCPerLine" => config.print_c_per_line = int().unwrap_or_default(),
        "PrintCLength" => config.print_c_length = int().unwrap_or_default(),
        "ForbidUpdateCheck" => config.forbid_update_check = boolean().unwrap_or_default(),
        "AllowLongInputByMouse" => {
            config.allow_long_input_by_mouse = boolean().unwrap_or_default();
        }
        "UseLazyLoading" => config.use_lazy_loading = boolean().unwrap_or_default(),
        "MoneyLabel" => config.money_label = string().unwrap_or_default().into(),
        "MoneyFirst" => config.money_first = boolean().unwrap_or_default(),
        "LoadLabel" => config.load_label = string().unwrap_or_default().into(),
        "DrawLineString" => config.draw_line_string = string().unwrap_or_default().into(),
        "BarChar1" => {
            if let Some(value) = string().and_then(single_char) {
                config.bar_char1 = value;
            }
        }
        "BarChar2" => {
            if let Some(value) = string().and_then(single_char) {
                config.bar_char2 = value;
            }
        }
        "TimeupLabel" => config.timeup_label = string().unwrap_or_default().into(),
        "MaxShopItem" => config.max_shop_item = int().unwrap_or_default(),
        "TitleMenuString0" => config.title_menu_string0 = string().unwrap_or_default().into(),
        "TitleMenuString1" => config.title_menu_string1 = string().unwrap_or_default().into(),
        "ComAbleDefault" => config.com_able_default = int().unwrap_or_default(),
        "ExpLvDef" => sync_int_list(string(), &mut config.exp_levels),
        "PalamLvDef" => sync_int_list(string(), &mut config.palam_levels),
        "pbandDef" => config.pband_default = int().unwrap_or_default(),
        "RelationDef" => config.relation_default = int().unwrap_or_default(),
        "StainDefault" => sync_int_list(string(), &mut config.stain_default),
        "useLanguage" => {
            config.east_asian_language = match string().unwrap_or_default() {
                "KOREAN" => EastAsianLanguage::Korean,
                "CHINESE_HANS" => EastAsianLanguage::ChineseHans,
                "CHINESE_HANT" => EastAsianLanguage::ChineseHant,
                _ => EastAsianLanguage::Japanese,
            };
        }
        _ => {}
    }
}

fn sync_int_list(value: Option<&str>, target: &mut Vec<i64>) {
    let Some(value) = value else {
        return;
    };
    if let Ok(values) = value
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
    {
        *target = values;
    }
}

fn parse_color(value: &str) -> Option<u32> {
    let components = value
        .split(',')
        .map(str::trim)
        .map(str::parse::<u8>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    match components.as_slice() {
        [red, green, blue] => {
            Some((u32::from(*red) << 16) | (u32::from(*green) << 8) | u32::from(*blue))
        }
        _ => None,
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_uppercase().as_str() {
        "1" | "YES" | "TRUE" => Some(true),
        "0" | "NO" | "FALSE" => Some(false),
        _ if value.trim() == "前" => Some(true),
        _ if value.trim() == "後" => Some(false),
        _ => value.trim().parse::<i32>().ok().map(|value| value != 0),
    }
}

fn parse_config_integer(code: &str, value: &str) -> Option<i64> {
    if matches!(code, "LastKey" | "pbandDef" | "RelationDef") {
        value.trim().parse().ok()
    } else {
        value.trim().parse::<i32>().ok().map(i64::from)
    }
}

fn single_char(value: &str) -> Option<char> {
    let mut chars = value.chars();
    let value = chars.next()?;
    (value.len_utf16() == 1 && chars.next().is_none()).then_some(value)
}

fn numeric_values(variable: &str, source: &str) -> Vec<BundleVariable> {
    let mut output = Vec::new();
    visit_rows(source, |row| {
        if let (Some(index), Some(value)) = (
            row.get(0).and_then(|value| value.trim().parse().ok()),
            row.get(1).and_then(|value| value.trim().parse().ok()),
        ) && index >= 0
        {
            output.push(indexed_int(variable, index, value));
        }
        true
    });
    output
}

pub fn renames(path: &str, source: &str) -> Vec<SourceRename> {
    if !project_format_is(path, "rename") {
        return Vec::new();
    }
    let mut values = std::collections::BTreeMap::new();
    for raw in normalized_source(source).lines() {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let mut separator = None;
        for (index, value) in line.char_indices() {
            if value == ',' && !line[..index].ends_with('\\') && separator.replace(index).is_some()
            {
                separator = None;
                break;
            }
        }
        let Some(separator) = separator else {
            continue;
        };
        let (replacement, alias) = line.split_at(separator);
        let replacement = replacement.trim();
        let alias = alias[1..].trim();
        values.insert(format!("[[{alias}]]"), replacement.to_owned());
    }
    values
        .into_iter()
        .map(|(key, value)| SourceRename { key, value })
        .collect()
}

pub fn gamebase(source: &str) -> Vec<BundleVariable> {
    let mut values = PROJECT_GAMEBASE_FIELDS
        .iter()
        .flat_map(|field| {
            field.variables.iter().map(|variable| match field.kind {
                ProjectGameBaseFieldKind::Integer => int(variable, field.default_int),
                ProjectGameBaseFieldKind::String | ProjectGameBaseFieldKind::WindowTitle => {
                    string(variable, field.default_string)
                }
                ProjectGameBaseFieldKind::RuntimeVersion => unreachable!(),
            })
        })
        .collect::<Vec<_>>();
    let mut explicit_window_title = false;
    for raw in normalized_source(source).lines() {
        let Some((label, value)) = gamebase_row(raw) else {
            continue;
        };
        let Some(field) = brera_core::project_gamebase_field(label) else {
            continue;
        };
        let parsed = match field.kind {
            ProjectGameBaseFieldKind::Integer => parse_integer(value.trim()).map(InitialValue::Int),
            ProjectGameBaseFieldKind::String | ProjectGameBaseFieldKind::WindowTitle => {
                Some(InitialValue::String(value.into()))
            }
            ProjectGameBaseFieldKind::RuntimeVersion => None,
        };
        let Some(parsed) = parsed else {
            if field.variables.contains(&"GAMEBASE_VERSION")
                && let Some(entry) = values
                    .iter_mut()
                    .find(|entry| entry.name == "GAMEBASE_VERSION")
            {
                entry.value = Some(InitialValue::Int(0));
            }
            continue;
        };
        if field.kind == ProjectGameBaseFieldKind::WindowTitle {
            explicit_window_title = true;
        }
        for variable in field.variables {
            if let Some(entry) = values.iter_mut().find(|entry| entry.name == *variable) {
                entry.value = Some(parsed.clone());
            }
        }
    }
    if !explicit_window_title {
        let title = initial_string(&values, "GAMEBASE_TITLE");
        let version = initial_int(&values, "GAMEBASE_VERSION");
        let window_title = if title.is_empty() {
            "Emuera".into()
        } else {
            format!("{title} {}", version_text(version))
        };
        if let Some(entry) = values.iter_mut().find(|entry| entry.name == "WINDOW_TITLE") {
            entry.value = Some(InitialValue::String(window_title));
        }
    }
    values
}

fn initial_int(values: &[BundleVariable], name: &str) -> i64 {
    values
        .iter()
        .find(|entry| entry.name == name)
        .and_then(|entry| match entry.value.as_ref() {
            Some(InitialValue::Int(value)) => Some(*value),
            _ => None,
        })
        .unwrap_or_default()
}

fn initial_string<'a>(values: &'a [BundleVariable], name: &str) -> &'a str {
    values
        .iter()
        .find(|entry| entry.name == name)
        .and_then(|entry| match entry.value.as_ref() {
            Some(InitialValue::String(value)) => Some(value.as_str()),
            _ => None,
        })
        .unwrap_or_default()
}

fn version_text(version: i64) -> String {
    let fraction = version.rem_euclid(1_000);
    if fraction % 10 == 0 {
        format!("{}.{:02}", version / 1_000, fraction / 10)
    } else {
        format!("{}.{fraction:03}", version / 1_000)
    }
}

fn variable_sizes(source: &str) -> Vec<BundleVariable> {
    let mut settings = parse_variable_size_settings(source);
    for relation in PROJECT_VARIABLE_SIZE_RELATIONS {
        match relation.kind {
            ProjectVariableSizeRelationKind::Pair | ProjectVariableSizeRelationKind::Item => {
                reconcile_group(&mut settings, relation.variables);
            }
            ProjectVariableSizeRelationKind::Palam => {
                reconcile_palam(&mut settings, relation.variables);
            }
            ProjectVariableSizeRelationKind::Cdflag => reconcile_cdflag(
                &mut settings,
                relation.variables[0],
                relation.variables[1],
                relation.variables[2],
            ),
        }
    }
    settings
        .into_iter()
        .map(|(name, setting)| match setting {
            SizeSetting::Dimensions(dimensions) => layout(&name, &dimensions),
            SizeSetting::Forbidden => forbidden(&name),
        })
        .collect()
}

fn parse_variable_size_settings(source: &str) -> std::collections::BTreeMap<String, SizeSetting> {
    let mut settings = std::collections::BTreeMap::new();
    visit_rows(source, |row| {
        let Some(name) = row.get(0).map(|value| value.trim().to_uppercase()) else {
            return true;
        };
        let Some(spec) = brera_core::variable(&name) else {
            return true;
        };
        let values = row
            .iter()
            .skip(1)
            .take(spec.dimensions.len())
            .map(|value| value.trim().parse::<i64>())
            .collect::<Result<Vec<_>, _>>();
        let Ok(values) = values else {
            return true;
        };
        let Some(first) = values.first().copied() else {
            return true;
        };
        if first < 0 {
            if spec.can_forbid {
                settings.insert(name, SizeSetting::Forbidden);
            }
            return true;
        }
        if first == 0 || values.len() < spec.dimensions.len() {
            return true;
        }
        let dimensions = values
            .into_iter()
            .take(spec.dimensions.len())
            .map(u32::try_from)
            .collect::<Result<Vec<_>, _>>();
        let Ok(dimensions) = dimensions else {
            return true;
        };
        if (dimensions.len() == 1 && dimensions[0] < 100) || !valid_dimensions(&dimensions) {
            return true;
        }
        settings.insert(name, SizeSetting::Dimensions(dimensions));
        true
    });
    settings
}

#[derive(Clone)]
enum SizeSetting {
    Dimensions(Vec<u32>),
    Forbidden,
}

fn valid_dimensions(dimensions: &[u32]) -> bool {
    if dimensions.is_empty()
        || dimensions
            .iter()
            .any(|value| *value == 0 || *value > 1_000_000)
    {
        return false;
    }
    let limit = if dimensions.len() == 3 {
        10_000_000_u64
    } else {
        1_000_000
    };
    dimensions
        .iter()
        .try_fold(1_u64, |total, value| total.checked_mul(u64::from(*value)))
        .is_some_and(|total| total <= limit)
}

fn reconcile_group(settings: &mut std::collections::BTreeMap<String, SizeSetting>, group: &[&str]) {
    let dimensions = group
        .iter()
        .filter_map(|name| settings.get(*name))
        .filter_map(|setting| match setting {
            SizeSetting::Dimensions(value) => Some(value),
            SizeSetting::Forbidden => None,
        })
        .fold(None::<Vec<u32>>, |current, value| {
            Some(current.map_or_else(
                || value.clone(),
                |mut current| {
                    for (target, value) in current.iter_mut().zip(value) {
                        *target = (*target).max(*value);
                    }
                    current
                },
            ))
        });
    let setting = dimensions.map_or(SizeSetting::Forbidden, SizeSetting::Dimensions);
    if group.iter().any(|name| settings.contains_key(*name)) {
        for name in group {
            settings.insert((*name).into(), setting.clone());
        }
    }
}

fn reconcile_palam(
    settings: &mut std::collections::BTreeMap<String, SizeSetting>,
    variables: &[&str],
) {
    let [palam, juel, name] = variables else {
        return;
    };
    let palam_setting = settings.get(*palam).cloned();
    let juel_setting = settings.get(*juel).cloned();
    let name_setting = settings.get(*name).cloned();
    if palam_setting.is_none() && juel_setting.is_none() && name_setting.is_none() {
        return;
    }
    let mut palam_length = setting_length(palam_setting.as_ref(), default_length(palam));
    let mut juel_length = setting_length(juel_setting.as_ref(), default_length(juel));
    let mut name_length = setting_length(name_setting.as_ref(), default_length(name));
    if palam_setting.is_some() || juel_setting.is_some() {
        let main_length = palam_length.max(juel_length);
        if name_setting.is_some() {
            if name_length != main_length {
                let length = name_length.max(main_length);
                if palam_length == main_length {
                    palam_length = length;
                }
                if juel_length == main_length {
                    juel_length = length;
                }
                name_length = length;
            }
        } else {
            name_length = main_length;
        }
    } else {
        palam_length = name_length;
        if name_length < juel_length {
            name_length = juel_length;
        }
    }
    settings.insert((*palam).into(), length_setting(palam_length));
    if juel_setting.is_some() {
        settings.insert((*juel).into(), length_setting(juel_length));
    }
    settings.insert((*name).into(), length_setting(name_length));
}

fn default_length(name: &str) -> u32 {
    brera_core::variable(name)
        .and_then(|spec| spec.dimensions.first().copied())
        .unwrap_or(1)
}

fn setting_length(setting: Option<&SizeSetting>, default: u32) -> u32 {
    match setting {
        Some(SizeSetting::Dimensions(dimensions)) => dimensions[0],
        Some(SizeSetting::Forbidden) => 0,
        None => default,
    }
}

fn length_setting(length: u32) -> SizeSetting {
    if length == 0 {
        SizeSetting::Forbidden
    } else {
        SizeSetting::Dimensions(vec![length])
    }
}

fn reconcile_cdflag(
    settings: &mut std::collections::BTreeMap<String, SizeSetting>,
    main_name: &str,
    first_name: &str,
    second_name: &str,
) {
    let main = settings.get(main_name).cloned();
    let first = settings.get(first_name).cloned();
    let second = settings.get(second_name).cloned();
    if main.is_none() && first.is_none() && second.is_none() {
        return;
    }
    if matches!(main, Some(SizeSetting::Forbidden))
        && !matches!(first, Some(SizeSetting::Dimensions(_)))
        && !matches!(second, Some(SizeSetting::Dimensions(_)))
    {
        settings.insert(main_name.into(), SizeSetting::Forbidden);
        settings.insert(first_name.into(), SizeSetting::Forbidden);
        settings.insert(second_name.into(), SizeSetting::Forbidden);
        return;
    }
    let default = brera_core::variable(main_name)
        .map(|spec| spec.dimensions)
        .unwrap_or(&[1, 1]);
    let mut dimensions = match main {
        Some(SizeSetting::Dimensions(value)) => value,
        _ => default.to_vec(),
    };
    dimensions.resize(2, 1);
    if let Some(SizeSetting::Dimensions(value)) = first {
        dimensions[0] = dimensions[0].max(value[0]);
    }
    if let Some(SizeSetting::Dimensions(value)) = second {
        dimensions[1] = dimensions[1].max(value[0]);
    }
    if valid_dimensions(&dimensions) {
        settings.insert(
            main_name.into(),
            SizeSetting::Dimensions(dimensions.clone()),
        );
        settings.insert(
            first_name.into(),
            SizeSetting::Dimensions(vec![dimensions[0]]),
        );
        settings.insert(
            second_name.into(),
            SizeSetting::Dimensions(vec![dimensions[1]]),
        );
    }
}

fn names(spec: &brera_core::ProjectNameTableSpec, source: &str) -> Vec<BundleVariable> {
    let mut variables = Vec::new();
    visit_rows(source, |row| {
        let Some(index) = row
            .get(0)
            .and_then(|value| value.trim().parse::<i64>().ok())
        else {
            return true;
        };
        let Some(name) = row.get(1) else {
            return true;
        };
        if index < 0 {
            return true;
        }
        if let Some(variable) = spec.name_variable {
            variables.push(indexed_string(variable, index, name));
        }
        if let Some(variable) = spec.string_variable {
            variables.push(indexed_string(variable, index, name));
        }
        if let Some(variable) = spec.price_variable
            && let Some(price) = row.get(2).and_then(|value| value.trim().parse().ok())
        {
            variables.push(indexed_int(variable, index, price));
        }
        true
    });
    variables
}

fn validate_project_capacity(files: &[ProjectFile]) -> Result<(), String> {
    validate_project_capacity_with_limits(files, MAX_PROJECT_RECORDS, MAX_PROJECT_GENERATED_OBJECTS)
}

fn validate_project_capacity_with_limits(
    files: &[ProjectFile],
    max_records: usize,
    max_objects: usize,
) -> Result<(), String> {
    let mut records = 0_usize;
    let mut objects = 0_usize;
    for file in files {
        let Some(format) = brera_core::project_data_format(&file.path) else {
            continue;
        };
        let file_records = logical_line_count(&file.text);
        records = records
            .checked_add(file_records)
            .filter(|records| *records <= max_records)
            .ok_or_else(|| {
                format!(
                    "{} [E_PROJECT_RECORD_LIMIT] project data contains too many records",
                    file.path
                )
            })?;
        if format.id == "gamebase" {
            let gamebase_objects = PROJECT_GAMEBASE_FIELDS
                .iter()
                .map(|field| field.variables.len())
                .sum::<usize>();
            objects = objects
                .checked_add(gamebase_objects)
                .filter(|objects| *objects <= max_objects)
                .ok_or_else(|| {
                    format!(
                        "{} [E_PROJECT_OBJECT_LIMIT] project data generates too many objects",
                        file.path
                    )
                })?;
        }
        if matches!(format.id, "rename" | "replace" | "runtime-config") {
            objects = objects
                .checked_add(file_records)
                .filter(|objects| *objects <= max_objects)
                .ok_or_else(|| {
                    format!(
                        "{} [E_PROJECT_OBJECT_LIMIT] project data generates too many objects",
                        file.path
                    )
                })?;
            continue;
        }
        let name_table = matches!(format.id, "name-table" | "alias-table")
            .then(|| file_stem(&file.path))
            .and_then(|stem| brera_core::project_name_table(&stem));
        let mut error = None;
        visit_rows(&file.text, |row| {
            let generated = match format.id {
                "gamebase" | "anchor-translation" => 0,
                "name-table" => name_table.map_or(0, |spec| {
                    usize::from(spec.name_variable.is_some())
                        + usize::from(spec.string_variable.is_some())
                        + usize::from(spec.price_variable.is_some())
                        + spec.targets.len()
                }),
                "alias-table" => name_table.map_or(0, |spec| spec.targets.len()),
                "variable-size" => 3,
                "extended-data" => row.len().saturating_sub(1),
                _ => 1,
            };
            let Some(next_objects) = objects
                .checked_add(generated)
                .filter(|objects| *objects <= max_objects)
            else {
                error = Some(format!(
                    "{} [E_PROJECT_OBJECT_LIMIT] project data generates too many objects",
                    file.path
                ));
                return false;
            };
            objects = next_objects;
            true
        });
        if let Some(error) = error {
            return Err(error);
        }
    }
    Ok(())
}

fn logical_line_count(source: &str) -> usize {
    let bytes = source.as_bytes();
    let mut lines = usize::from(!bytes.is_empty());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines += usize::from(index + 1 < bytes.len());
            }
            b'\r' => {
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 1;
                }
                lines += usize::from(index + 1 < bytes.len());
            }
            _ => {}
        }
        index += 1;
    }
    lines
}

fn visit_rows(source: &str, mut visit: impl FnMut(&csv::StringRecord) -> bool) {
    stream_csv_rows(source, false, |row| {
        let Ok(record) = row else {
            return true;
        };
        if record
            .get(0)
            .is_some_and(|value| value.trim_start().starts_with(';'))
        {
            return true;
        }
        visit(&record)
    });
}

struct CsvRowError {
    line: usize,
    message: String,
}

fn stream_csv_rows(
    source: &str,
    report_unclosed_quote: bool,
    mut visit: impl FnMut(Result<csv::StringRecord, CsvRowError>) -> bool,
) {
    let source = source.trim_start_matches('\u{feff}');
    let normalized = normalized_source(source);
    let source = normalized.as_ref();
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .comment(Some(b';'))
        .from_reader(source.as_bytes());
    let mut stopped = false;
    for record in reader.records() {
        let result = record.map_err(|error| CsvRowError {
            line: error
                .position()
                .map_or(1, |position| position.line() as usize),
            message: error.to_string(),
        });
        if !visit(result) {
            stopped = true;
            break;
        }
    }
    if report_unclosed_quote
        && !stopped
        && let Some(line) = unclosed_csv_quote_line(source)
    {
        visit(Err(CsvRowError {
            line,
            message: "unterminated quoted field".into(),
        }));
    }
}

fn normalized_source(source: &str) -> Cow<'_, str> {
    if source.contains('\r') {
        Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(source)
    }
}

fn file_stem(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim()
        .to_uppercase()
}

fn project_format_is(path: &str, id: &str) -> bool {
    brera_core::project_data_format(path).is_some_and(|format| format.id == id)
}

fn parse_integer(value: &str) -> Option<i64> {
    value.parse().ok().or_else(|| {
        let sign = usize::from(value.starts_with(['+', '-']));
        let digits = value[sign..].bytes().take_while(u8::is_ascii_digit).count();
        (digits != 0)
            .then(|| value[..sign + digits].parse().ok())
            .flatten()
    })
}

fn gamebase_version_defined(source: &str) -> bool {
    let mut defined = false;
    for raw in normalized_source(source).lines() {
        let Some((label, value)) = gamebase_row(raw) else {
            continue;
        };
        let Some(field) = brera_core::project_gamebase_field(label) else {
            continue;
        };
        if field.variables.contains(&"GAMEBASE_VERSION") {
            defined = parse_integer(value.trim()).is_some();
        }
    }
    defined
}

fn layout(name: &str, dimensions: &[u32]) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: None,
        dimensions: Some(dimensions.into()),
        forbidden: false,
    }
}

fn forbidden(name: &str) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: None,
        dimensions: None,
        forbidden: true,
    }
}

fn int(name: &str, value: i64) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: Some(InitialValue::Int(value)),
        dimensions: None,
        forbidden: false,
    }
}

fn indexed_int(name: &str, index: i64, value: i64) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: vec![index],
        value: Some(InitialValue::Int(value)),
        dimensions: None,
        forbidden: false,
    }
}

fn string(name: &str, value: &str) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: Vec::new(),
        value: Some(InitialValue::String(value.into())),
        dimensions: None,
        forbidden: false,
    }
}

fn indexed_string(name: &str, index: i64, value: &str) -> BundleVariable {
    BundleVariable {
        name: name.into(),
        indices: vec![index],
        value: Some(InitialValue::String(value.into())),
        dimensions: None,
        forbidden: false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use brera_core::{
        BundleVariable, EastAsianLanguage, ExtendedDataConfig, InitialValue, ProgramBundle,
        ProjectConfig,
    };

    use super::{
        ProjectFile, apply_aliases, apply_config, apply_debug_config, apply_replace,
        character_templates, erd_index_names, extended_data, gamebase, gamebase_version_defined,
        metadata, name_indices, prepare, prepare_with_warnings, renames, resolve_project_config,
        script_index_names, validate_gamebase, validate_project_capacity_with_limits,
        validate_variable_sizes,
    };

    #[test]
    fn parses_gamebase_defaults_and_utf8_values() {
        let values = gamebase(
            "\u{feff}; comment\r\nコード,12345 note\r\nバージョン,321 beta\r\nバージョン違い認める,300\r\nタイトル,테스트\r\n作者,Brera\r\nアイテムなし,1\r\nバージョン情報URL,https://example.test/version\r\nバージョン名,v0.321\r\n",
        );
        assert_eq!(values.len(), 13);
        assert_eq!(super::parse_integer("-12 note"), Some(-12));
        assert_eq!(super::parse_integer("+34 note"), Some(34));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_VERSION" && entry.value == Some(InitialValue::Int(321))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_GAMECODE" && entry.value == Some(InitialValue::Int(12345))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_TITLE"
                && entry.value == Some(InitialValue::String("테스트".into()))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_AUTHER"
                && entry.value == Some(InitialValue::String("Brera".into()))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_ALLOWVERSION" && entry.value == Some(InitialValue::Int(300))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "GAMEBASE_DEFAULTCHARA" && entry.value == Some(InitialValue::Int(-1))
        }));
        assert!(values.iter().any(|entry| {
            entry.name == "WINDOW_TITLE"
                && entry.value == Some(InitialValue::String("테스트 0.321".into()))
        }));
        assert!(!values.iter().any(|entry| entry.name == "GAMEBASE_CODE"));
        assert!(
            gamebase("最小適用可能バージョン,100\n")
                .iter()
                .any(|entry| {
                    entry.name == "GAMEBASE_ALLOWVERSION"
                        && entry.value == Some(InitialValue::Int(-1))
                })
        );
        assert!(
            validate_gamebase(
                "CSV/GameBase.csv",
                "動作に必要なEmueraのバージョン,1.824.0.0\n"
            )
            .is_ok()
        );
        assert!(
            validate_gamebase(
                "CSV/GameBase.csv",
                "動作に必要なEmueraのバージョン,invalid\n"
            )
            .is_ok()
        );
        assert_eq!(
            validate_gamebase(
                "CSV/GameBase.csv",
                "; comment\n動作に必要なEmueraのバージョン,1.824.1.0\n"
            )
            .unwrap_err(),
            "CSV/GameBase.csv:2:1 [E_GAMEBASE_RUNTIME_VERSION] project requires Emuera 1.824.1.0, but the emuee profile targets 1.824.0.0"
        );
        assert_eq!(
            validate_gamebase(
                "CSV/GameBase.csv",
                "; comment\n動作に必要なEmueraのバージョン,1.824.1.0,annotation\n"
            )
            .unwrap_err(),
            "CSV/GameBase.csv:2:1 [E_GAMEBASE_RUNTIME_VERSION] project requires Emuera 1.824.1.0, but the emuee profile targets 1.824.0.0"
        );
        assert!(
            validate_gamebase(
                "CSV/GameBase.csv",
                "動作に必要なEmueraのバージョン,1.824.0.0,annotation\n"
            )
            .is_ok()
        );
    }

    #[test]
    fn preserves_significant_csv_string_whitespace() {
        let value = |values: &[BundleVariable], name: &str, indices: &[i64]| {
            values
                .iter()
                .find(|entry| entry.name == name && entry.indices == indices)
                .and_then(|entry| entry.value.clone())
        };
        let gamebase_values = gamebase(
            "タイトル,  Game title  \n作者,  Author  \nウィンドウタイトル,  Window title  \n",
        );
        assert_eq!(
            value(&gamebase_values, "GAMEBASE_TITLE", &[]),
            Some(InitialValue::String("  Game title  ".into()))
        );
        assert_eq!(
            value(&gamebase_values, "GAMEBASE_AUTHER", &[]),
            Some(InitialValue::String("  Author  ".into()))
        );
        assert_eq!(
            value(&gamebase_values, "WINDOW_TITLE", &[]),
            Some(InitialValue::String("  Window title  ".into()))
        );

        let names = metadata("CSV/ABL.csv", "0,  Ability  \n");
        assert_eq!(
            value(&names, "ABLNAME", &[0]),
            Some(InitialValue::String("  Ability  ".into()))
        );
        let strings = metadata("CSV/STR.csv", "0,  Text  \n");
        assert_eq!(
            value(&strings, "STR", &[0]),
            Some(InitialValue::String("  Text  ".into()))
        );

        let templates = character_templates(
            "CSV/Chara0.csv",
            "NO,0\nNAME,  Name  \nCALLNAME,  Callname  \nNICKNAME,  Nickname  \nMASTERNAME,  Master  \nCSTR,0,  Description  \nENDCHR\n",
            &HashMap::new(),
        );
        let values = &templates[0].values;
        assert_eq!(
            values
                .iter()
                .find(|entry| entry.name == "NAME")
                .and_then(|entry| entry.value.clone()),
            Some(InitialValue::String("  Name  ".into()))
        );
        assert_eq!(
            values
                .iter()
                .find(|entry| entry.name == "CALLNAME")
                .and_then(|entry| entry.value.clone()),
            Some(InitialValue::String("  Callname  ".into()))
        );
        assert_eq!(
            values
                .iter()
                .find(|entry| entry.name == "CSTR" && entry.indices == [0])
                .and_then(|entry| entry.value.clone()),
            Some(InitialValue::String("  Description  ".into()))
        );
    }

    #[test]
    fn gamebase_version_definition_tracks_the_final_row() {
        assert!(gamebase_version_defined("バージョン,0\n"));
        assert!(!gamebase_version_defined(
            "バージョン,321\nバージョン,invalid\n"
        ));
        assert!(gamebase_version_defined(
            "バージョン,invalid\nバージョン,321\n"
        ));
        assert_eq!(
            gamebase("バージョン,321\nバージョン,invalid\n")
                .into_iter()
                .find(|entry| entry.name == "GAMEBASE_VERSION")
                .and_then(|entry| entry.value),
            Some(InitialValue::Int(0))
        );
    }

    #[test]
    fn name_indices_resolve_final_values_before_low_index_lookup() {
        let names = name_indices(&metadata("CSV/ABL.csv", "0,Old\n0,New\n1,New\n2,Other\n"));
        let table = &names["ABLNAME"];
        assert_eq!(table.get("New"), Some(&0));
        assert_eq!(table.get("Other"), Some(&2));
        assert!(!table.contains_key("Old"));
    }

    #[test]
    fn name_indices_include_both_cdflag_axes() {
        let values = [
            super::indexed_string("CDFLAGNAME1", 1, "Row"),
            super::indexed_string("CDFLAGNAME2", 2, "Col"),
        ];
        let names = name_indices(&values);
        assert_eq!(names["CDFLAGNAME1"].get("Row"), Some(&1));
        assert_eq!(names["CDFLAGNAME2"].get("Col"), Some(&2));
        let entries = script_index_names(&names);
        assert!(
            entries.iter().any(|entry| entry.variable == "CDFLAG"
                && entry.dimension == 0
                && entry.index == 1)
        );
        assert!(
            entries.iter().any(|entry| entry.variable == "CDFLAG"
                && entry.dimension == 1
                && entry.index == 2)
        );
    }

    #[test]
    fn name_indices_skip_empty_reverse_names_but_keep_whitespace() {
        let values = metadata("CSV/ABL.csv", "0,Health\n1,\n2,  \n");
        let names = name_indices(&values);
        let table = &names["ABLNAME"];
        assert!(!table.contains_key(""));
        assert_eq!(table.get("  "), Some(&2));
        assert!(values.iter().any(|entry| {
            entry.name == "ABLNAME"
                && entry.indices == [1]
                && entry.value == Some(InitialValue::String(String::new()))
        }));
    }

    #[test]
    fn character_templates_keep_same_number_across_csv_files() {
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                ProjectFile {
                    path: "CSV/Chara0.csv".into(),
                    text: "NO,7\nNAME,first\nENDCHR\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara1.csv".into(),
                    text: "NO,7\nNAME,second\nENDCHR\n".into(),
                    layer: 0,
                },
            ],
        )
        .unwrap();
        let names = bundle
            .character_templates
            .iter()
            .map(|template| {
                (
                    template.csv_no,
                    template
                        .values
                        .iter()
                        .find(|value| value.name == "NAME")
                        .and_then(|value| value.value.clone()),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            vec![
                (0, Some(InitialValue::String("first".into()))),
                (1, Some(InitialValue::String("second".into())))
            ]
        );
    }

    #[test]
    fn character_csv_prefix_selection_preserves_file_order() {
        for reverse in [false, true] {
            let mut files = vec![
                ProjectFile {
                    path: "CSV/Chara0a.csv".into(),
                    text: "NO,10\nNAME,first\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara0b.csv".into(),
                    text: "NO,1\nNAME,second\n".into(),
                    layer: 0,
                },
            ];
            if reverse {
                files.reverse();
            }
            let bundle = prepare(
                ProgramBundle {
                    sources: vec![brera_core::ProgramSource {
                        path: "MAIN.ERB".into(),
                        layer: 0,
                        text: "@SYSTEM_TITLE\nADDDEFCHARA\nPRINTVL NO:0\nPRINTSL NAME:0\nRETURN\n"
                            .into(),
                    }],
                    ..ProgramBundle::default()
                },
                files,
            )
            .unwrap();
            let mut vm = brera_vm::Vm::new(brera_core::compile_bundle(bundle).unwrap());
            let mut text = String::new();
            loop {
                match vm.run(1000) {
                    brera_vm::VmEvent::OutputBatch { ops } => {
                        for op in ops {
                            if let brera_vm::OutputOp::Text { text: value } = op {
                                text.push_str(&value.to_string_lossy());
                            }
                        }
                    }
                    brera_vm::VmEvent::Yield => {}
                    brera_vm::VmEvent::Halt { .. } => break,
                    event => panic!("unexpected event: {event:?}"),
                }
            }
            assert_eq!(text, "10first");
        }
    }

    #[test]
    fn character_number_header_respects_case_without_changing_field_case() {
        for (ignore_case, header, count) in [(false, "no", 0), (false, "NO", 1), (true, "no", 1)] {
            let mut config = ProjectConfig::default();
            config.runtime_values.insert(
                "IgnoreCase".into(),
                brera_core::ProjectConfigValue::Int(i64::from(ignore_case)),
            );
            let bundle = prepare(
                ProgramBundle {
                    project_config: Some(config),
                    ..ProgramBundle::default()
                },
                vec![ProjectFile {
                    path: "CSV/Chara1.csv".into(),
                    text: format!("{header},1\nname,hero\n"),
                    layer: 0,
                }],
            )
            .unwrap();
            assert_eq!(bundle.character_templates.len(), count);
            if count != 0 {
                assert!(
                    bundle.character_templates[0]
                        .values
                        .iter()
                        .any(|value| value.name == "NAME"
                            && value.value == Some(InitialValue::String("hero".into())))
                );
            }
        }
    }

    #[test]
    fn higher_layer_character_csv_replaces_same_csv_identity() {
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                ProjectFile {
                    path: "CSV/Chara0.csv".into(),
                    text: "NO,7\nNAME,base\nENDCHR\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara0.csv".into(),
                    text: "NO,7\nNAME,override\nENDCHR\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert_eq!(bundle.character_templates.len(), 1);
        assert_eq!(bundle.character_templates[0].csv_no, 0);
        assert!(bundle.character_templates[0].values.iter().any(|value| {
            value.name == "NAME" && value.value == Some(InitialValue::String("override".into()))
        }));
    }

    #[test]
    fn higher_layer_character_number_replaces_lower_csv_files() {
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                ProjectFile {
                    path: "CSV/Chara0.csv".into(),
                    text: "NO,7\nNAME,base-zero\nENDCHR\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara1.csv".into(),
                    text: "NO,7\nNAME,base-one\nENDCHR\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara2.csv".into(),
                    text: "NO,7\nNAME,override\nENDCHR\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert_eq!(bundle.character_templates.len(), 1);
        assert_eq!(bundle.character_templates[0].csv_no, 2);
        assert!(bundle.character_templates[0].values.iter().any(|value| {
            value.name == "NAME" && value.value == Some(InitialValue::String("override".into()))
        }));
    }

    #[test]
    fn applies_compatibility_callname_after_character_merge() {
        let mut config = ProjectConfig::default();
        config.runtime_values.insert(
            "CompatiCALLNAME".into(),
            brera_core::ProjectConfigValue::Int(1),
        );
        let bundle = prepare(
            ProgramBundle {
                project_config: Some(config),
                ..ProgramBundle::default()
            },
            vec![ProjectFile {
                path: "CSV/Chara0.csv".into(),
                text: "NO,1\nNAME,SubjectA\nENDCHR\nNO,2\nNAME,SubjectB\nCALLNAME,\nENDCHR\nNO,3\nNAME,SubjectC\nCALLNAME,Sub\nENDCHR\n".into(),
                layer: 0,
            }],
        )
        .unwrap();
        let callname = |no| {
            bundle
                .character_templates
                .iter()
                .find(|template| template.no == no)
                .and_then(|template| {
                    template
                        .values
                        .iter()
                        .rev()
                        .find(|value| value.name == "CALLNAME" && value.indices.is_empty())
                })
                .and_then(|value| value.value.clone())
        };
        assert_eq!(callname(1), Some(InitialValue::String("SubjectA".into())));
        assert_eq!(callname(2), Some(InitialValue::String("SubjectB".into())));
        assert_eq!(callname(3), Some(InitialValue::String("Sub".into())));
    }

    #[test]
    fn gamebase_version_definition_respects_layer_precedence() {
        let base = ProgramBundle::default();
        let bundle = prepare(
            base.clone(),
            vec![
                ProjectFile {
                    path: "CSV/GameBase.csv".into(),
                    text: "バージョン,321\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/GameBase.csv".into(),
                    text: "バージョン,invalid\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert!(!bundle.gamebase_version_defined);
        let bundle = prepare(
            base,
            vec![
                ProjectFile {
                    path: "CSV/GameBase.csv".into(),
                    text: "バージョン,invalid\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/GameBase.csv".into(),
                    text: "バージョン,0\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert!(bundle.gamebase_version_defined);
    }

    #[test]
    fn preserves_incoming_gamebase_definition_without_gamebase_file() {
        let bundle = prepare(
            ProgramBundle {
                gamebase_version_defined: true,
                ..ProgramBundle::default()
            },
            Vec::new(),
        )
        .unwrap();
        assert!(bundle.gamebase_version_defined);
    }

    #[test]
    fn explicit_gamebase_version_override_preserves_definition_flag() {
        let bundle = prepare(
            ProgramBundle {
                gamebase_version_defined: true,
                initial_variables: vec![BundleVariable {
                    name: "GAMEBASE_VERSION".into(),
                    indices: Vec::new(),
                    value: Some(InitialValue::Int(123)),
                    dimensions: None,
                    forbidden: false,
                }],
                ..ProgramBundle::default()
            },
            vec![ProjectFile {
                path: "CSV/GameBase.csv".into(),
                text: "バージョン,invalid\n".into(),
                layer: 0,
            }],
        )
        .unwrap();
        let version = bundle
            .initial_variables
            .iter()
            .filter(|entry| entry.name == "GAMEBASE_VERSION" && entry.indices.is_empty())
            .filter_map(|entry| match entry.value {
                Some(InitialValue::Int(value)) => Some(value),
                _ => None,
            })
            .next_back();
        assert_eq!(version, Some(123));
        assert!(bundle.gamebase_version_defined);
    }

    #[test]
    fn normalizes_project_line_endings_without_changing_line_numbers() {
        assert!(matches!(
            super::normalized_source("a\nb"),
            std::borrow::Cow::Borrowed("a\nb")
        ));
        assert!(matches!(
            super::normalized_source("a\r\nb"),
            std::borrow::Cow::Owned(_)
        ));
        let lf = "; comment\n動作に必要なEmueraのバージョン,1.824.1.0\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(
            validate_gamebase("CSV/GameBase.csv", lf).unwrap_err(),
            validate_gamebase("CSV/GameBase.csv", &crlf).unwrap_err()
        );
        let mut lf_config = ProjectConfig::default();
        let mut crlf_config = ProjectConfig::default();
        let config = "お金の単位,원\n単位の位置,後\n";
        apply_replace("CSV/_Replace.csv", config, &mut lf_config);
        apply_replace(
            "CSV/_Replace.csv",
            &config.replace('\n', "\r\n"),
            &mut crlf_config,
        );
        assert_eq!(lf_config, crlf_config);
    }

    #[test]
    fn reports_malformed_csv_rows_without_changing_prepare_contract() {
        let (bundle, warnings) = prepare_with_warnings(
            ProgramBundle::default(),
            vec![ProjectFile {
                path: "CSV/ABL.als".into(),
                text: "1,Skill\n\"unterminated\n2,Other\n".into(),
                layer: 0,
            }],
        )
        .expect("malformed rows are warnings");
        assert_eq!(bundle.index_names.len(), 1);
        assert_eq!(bundle.index_names[0].name, "Skill");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "CSV/ABL.als");
        assert_eq!(warnings[0].line, 2);
        assert!(warnings[0].message.contains("malformed CSV row"));
        assert!(
            prepare(
                ProgramBundle::default(),
                vec![ProjectFile {
                    path: "CSV/ABL.als".into(),
                    text: "1,Skill\n".into(),
                    layer: 0,
                }],
            )
            .is_ok()
        );
    }

    #[test]
    fn csv_quote_warnings_ignore_comments_and_honor_field_boundaries() {
        let (_, warnings) = prepare_with_warnings(
            ProgramBundle::default(),
            vec![ProjectFile {
                path: "CSV/ABL.als".into(),
                text: "; comment containing \"\n1,Skill\nnot a quote \" here\n".into(),
                layer: 0,
            }],
        )
        .expect("comments and unquoted quote characters are valid CSV");
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    }

    #[test]
    fn csv_warnings_normalize_bom_and_crlf_before_reporting_lines() {
        let (_, warnings) = prepare_with_warnings(
            ProgramBundle::default(),
            vec![ProjectFile {
                path: "CSV/ABL.als".into(),
                text: "\u{feff}1,Skill\r\n\"unterminated\r\n".into(),
                layer: 0,
            }],
        )
        .expect("malformed rows are warnings");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].line, 2);
        assert!(warnings[0].message.contains("unterminated"));
    }

    #[test]
    fn anchor_translation_tables_bypass_generic_csv_quote_warnings() {
        let (_, warnings) = prepare_with_warnings(
            ProgramBundle::default(),
            vec![ProjectFile {
                path: "CSV/Abl_TR.csv".into(),
                text: "\"key,value\n".into(),
                layer: 0,
            }],
        )
        .expect("anchor translation rows use their own comma-separated format");
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    }

    #[test]
    fn loads_anchor_translation_tables_and_character_data_into_bundle() {
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                ProjectFile {
                    path: "CSV/PARAM.CSV".into(),
                    text: "".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Chara12.csv".into(),
                    text: "NO,4\nNAME,Original name\nCALLNAME,Original callname\nCSTR,2,Original CSTR\nCSTR,3,Untranslated CSTR\nENDCHR\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/Param_TR.csv".into(),
                    text: "Joy, Joyful\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/TRCHARA.csv".into(),
                    text: "NO,4\nNAME,Translated name\nCSTR,2,Translated string\nENDCHR,4,\n"
                        .into(),
                    layer: 0,
                },
            ],
        )
        .unwrap();
        assert!(bundle.translations.param_names);
        assert_eq!(
            bundle.translations.lookup_exact("Palam", "Joy"),
            Some(" Joyful")
        );
        assert_eq!(bundle.translations.characters[&4].name, "Translated name");
        assert_eq!(
            bundle.translations.characters[&4]
                .cstr
                .get(&2)
                .map(String::as_str),
            Some("Translated string")
        );
        let values = &bundle.character_templates[0].values;
        let value = |name: &str, index: Option<i64>| {
            values
                .iter()
                .find(|entry| entry.name == name && entry.indices.first().copied() == index)
                .and_then(|entry| entry.value.as_ref())
        };
        assert_eq!(
            value("NAME", None),
            Some(&InitialValue::String("Translated name".into()))
        );
        assert_eq!(
            value("CALLNAME", None),
            Some(&InitialValue::String(String::new()))
        );
        assert_eq!(
            value("CSTR", Some(2)),
            Some(&InitialValue::String("Translated string".into()))
        );
        assert_eq!(
            value("CSTR", Some(3)),
            Some(&InitialValue::String("Untranslated CSTR".into()))
        );
    }

    #[test]
    fn rejects_duplicate_anchor_translation_keys() {
        let result = prepare(
            ProgramBundle::default(),
            vec![ProjectFile {
                path: "CSV/Abl_TR.csv".into(),
                text: "Same,one\nSame,two\n".into(),
                layer: 0,
            }],
        );
        assert!(result.unwrap_err().contains("duplicate translation key"));
    }

    #[test]
    fn applies_data_layers_before_paths() {
        fn file(path: &str, text: &str, layer: i32) -> ProjectFile {
            ProjectFile {
                path: path.into(),
                text: text.into(),
                layer,
            }
        }
        fn value(bundle: &ProgramBundle, name: &str, indices: &[i64]) -> InitialValue {
            bundle
                .initial_variables
                .iter()
                .rev()
                .find(|entry| entry.name == name && entry.indices == indices)
                .and_then(|entry| entry.value.clone())
                .unwrap()
        }
        let project_config = file("emuera.config", "_Rename.csvを利用する:YES\n", 0);
        let high = prepare(
            ProgramBundle::default(),
            vec![
                file("CSV/Z/GAMEBASE.CSV", "コード,1\nタイトル,Project\n", 0),
                file("CSV/A/GAMEBASE.CSV", "コード,2\nタイトル,Extension\n", 100),
                file("CSV/Z/_Rename.csv", "Project,Token\n", 0),
                file("CSV/A/_Rename.csv", "Extension,Token\n", 100),
                file("CSV/Z/ABL.CSV", "0,Project\n", 0),
                file("CSV/A/ABL.CSV", "0,Extension\n", 100),
                project_config.clone(),
            ],
        )
        .unwrap();
        assert_eq!(value(&high, "GAMEBASE_GAMECODE", &[]), InitialValue::Int(2));
        assert_eq!(
            value(&high, "GAMEBASE_TITLE", &[]),
            InitialValue::String("Extension".into())
        );
        assert_eq!(
            value(&high, "ABLNAME", &[0]),
            InitialValue::String("Extension".into())
        );
        assert_eq!(
            high.renames
                .iter()
                .find(|rename| rename.key == "[[Token]]")
                .unwrap()
                .value,
            "Extension"
        );

        let low = prepare(
            ProgramBundle::default(),
            vec![
                file("CSV/A/GAMEBASE.CSV", "コード,1\nタイトル,Project\n", 0),
                file("CSV/Z/GAMEBASE.CSV", "コード,2\nタイトル,Extension\n", -100),
                file("CSV/A/_Rename.csv", "Project,Token\n", 0),
                file("CSV/Z/_Rename.csv", "Extension,Token\n", -100),
                file("CSV/A/ABL.CSV", "0,Project\n", 0),
                file("CSV/Z/ABL.CSV", "0,Extension\n", -100),
                project_config,
            ],
        )
        .unwrap();
        assert_eq!(value(&low, "GAMEBASE_GAMECODE", &[]), InitialValue::Int(1));
        assert_eq!(
            value(&low, "GAMEBASE_TITLE", &[]),
            InitialValue::String("Project".into())
        );
        assert_eq!(
            value(&low, "ABLNAME", &[0]),
            InitialValue::String("Project".into())
        );
        assert_eq!(
            low.renames
                .iter()
                .find(|rename| rename.key == "[[Token]]")
                .unwrap()
                .value,
            "Project"
        );
    }

    #[test]
    fn empty_name_rows_override_lower_project_layers() {
        let file = |path: &str, text: &str, layer| ProjectFile {
            path: path.into(),
            text: text.into(),
            layer,
        };
        let value = |bundle: &ProgramBundle, name: &str, index: i64| {
            bundle
                .initial_variables
                .iter()
                .rev()
                .find(|entry| entry.name == name && entry.indices == [index])
                .and_then(|entry| entry.value.clone())
        };
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                file("CSV/base/STR.csv", "3,Base\n", 0),
                file("CSV/patch/STR.csv", "3,\n", 1),
                file("CSV/base/ITEM.csv", "3,Potion,99\n", 0),
                file("CSV/patch/ITEM.csv", "3,,0\n", 1),
            ],
        )
        .unwrap();

        assert_eq!(
            value(&bundle, "STR", 3),
            Some(InitialValue::String(String::new()))
        );
        assert_eq!(
            value(&bundle, "ITEMNAME", 3),
            Some(InitialValue::String(String::new()))
        );
        assert_eq!(value(&bundle, "ITEMPRICE", 3), Some(InitialValue::Int(0)));

        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                file("CSV/base/STR.csv", "3,Base\n", 0),
                file("CSV/patch/STR.csv", "3\n", 1),
            ],
        )
        .unwrap();
        assert_eq!(
            value(&bundle, "STR", 3),
            Some(InitialValue::String("Base".into()))
        );
    }

    #[test]
    fn layered_duplicate_names_resolve_to_the_lowest_index() {
        let file = |path: &str, text: &str, layer| ProjectFile {
            path: path.into(),
            text: text.into(),
            layer,
        };
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                file("CSV/base/ABL.csv", "0,Shared\n", 0),
                file("CSV/patch/ABL.csv", "1,Shared\n", 1),
                file("CSV/Chara0.csv", "NO,0\nABL,Shared,7\nENDCHR\n", 1),
            ],
        )
        .unwrap();
        assert!(bundle.character_templates[0].values.iter().any(|value| {
            value.name == "ABL" && value.indices == [0] && value.value == Some(InitialValue::Int(7))
        }));
    }

    #[test]
    fn bounds_project_records_and_generated_objects_across_files() {
        let files = vec![
            ProjectFile {
                path: "CSV/base/ABL.csv".into(),
                text: "0,A\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "CSV/patch/ABL.csv".into(),
                text: "1,B\n".into(),
                layer: 1,
            },
        ];
        assert!(validate_project_capacity_with_limits(&files, 1, usize::MAX).is_err());
        assert!(validate_project_capacity_with_limits(&files[..1], usize::MAX, 1).is_err());
        assert!(validate_project_capacity_with_limits(&files, 2, 4).is_ok());
        let translations = [ProjectFile {
            path: "CSV/Abl_TR.csv".into(),
            text: "first,one\nsecond,two\n".into(),
            layer: 0,
        }];
        assert!(validate_project_capacity_with_limits(&translations, 1, usize::MAX).is_err());
    }

    #[test]
    fn parses_variable_sizes_and_paired_layouts() {
        let values = metadata(
            "CSV/VariableSize.csv",
            "ABLNAME,120\nTRAINNAME,1300,; inline comment\nITEMNAME,1400,\nPALAM,150\nCDFLAG,4,5,; inline comment\nGLOBAL,-1\nEXPLV,-1\nINVALID,0\n",
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "ABLNAME" && entry.dimensions == Some(vec![120]) })
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "ABL" && entry.dimensions == Some(vec![120]) })
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "CDFLAG" && entry.dimensions == Some(vec![4, 5]) })
        );
        assert!(
            values
                .iter()
                .any(|entry| entry.name == "GLOBAL" && entry.forbidden)
        );
        assert!(
            values
                .iter()
                .any(|entry| entry.name == "GLOBALNAME" && entry.forbidden)
        );
        assert!(!values.iter().any(|entry| entry.name == "EXPLV"));
        assert!(!values.iter().any(|entry| entry.name == "INVALID"));
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "TRAINNAME" && entry.dimensions == Some(vec![1300]) })
        );
        assert!(!values.iter().any(|entry| entry.name == "TRAIN"));
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "ITEMNAME" && entry.dimensions == Some(vec![1400]) })
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "ITEMPRICE" && entry.dimensions == Some(vec![1400]) })
        );
        assert!(!values.iter().any(|entry| entry.name == "ITEM"));
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "PALAM" && entry.dimensions == Some(vec![150]) })
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.name == "PALAMNAME" && entry.dimensions == Some(vec![200]) })
        );
        assert!(!values.iter().any(|entry| entry.name == "JUEL"));
    }

    #[test]
    fn rejects_mismatched_cdflag_dimensions() {
        assert_eq!(
            validate_variable_sizes(
                "CSV/VariableSize.csv",
                "CDFLAG,400,500\nCDFLAGNAME1,400\nCDFLAGNAME2,600\n"
            )
            .unwrap_err(),
            "CSV/VariableSize.csv:1:1 [E_VARIABLE_SIZE_CDFLAG] CDFLAG dimensions must exactly match CDFLAGNAME1 and CDFLAGNAME2"
        );
        assert!(
            validate_variable_sizes(
                "CSV/VariableSize.csv",
                "CDFLAG,400,500\nCDFLAGNAME1,400\nCDFLAGNAME2,500\n"
            )
            .is_ok()
        );
        assert_eq!(
            validate_variable_sizes(
                "CSV/VariableSize.csv",
                "CDFLAGNAME1,1000\nCDFLAGNAME2,1001\n"
            )
            .unwrap_err(),
            "CSV/VariableSize.csv:1:1 [E_VARIABLE_SIZE_CDFLAG_LIMIT] CDFLAG dimensions exceed 1,000,000 elements"
        );
    }

    #[test]
    fn parses_quoted_names_str_values_and_item_prices() {
        let names = metadata(
            "CSV/ABL.CSV",
            "invalid,Must not overwrite zero\n0,\"C, sense\"\n1,Technique\n",
        );
        assert_eq!(names.len(), 2);
        assert!(names.iter().any(|entry| {
            entry.name == "ABLNAME"
                && entry.indices == [0]
                && entry.value == Some(InitialValue::String("C, sense".into()))
        }));

        let strings = metadata("STR.CSV", "3,hello\n");
        assert!(strings.iter().any(|entry| {
            entry.name == "STR"
                && entry.indices == [3]
                && entry.value == Some(InitialValue::String("hello".into()))
        }));
        assert!(!strings.iter().any(|entry| entry.name == "STRNAME"));

        let string_names = metadata("STRNAME.csv", "3,Greeting\n");
        assert!(string_names.iter().any(|entry| {
            entry.name == "STRNAME"
                && entry.indices == [3]
                && entry.value == Some(InitialValue::String("Greeting".into()))
        }));

        let save_strings = metadata("SAVESTR.csv", "4,Summary\n");
        assert!(save_strings.iter().any(|entry| entry.name == "SAVESTRNAME"));
        assert!(metadata("JUEL.csv", "0,Invalid\n").is_empty());
        assert!(metadata("NOWEX.csv", "0,Invalid\n").is_empty());

        let items = metadata("ITEM.csv", "7,Potion,250\n");
        assert!(items.iter().any(|entry| {
            entry.name == "ITEMPRICE"
                && entry.indices == [7]
                && entry.value == Some(InitialValue::Int(250))
        }));
    }

    #[test]
    fn parses_character_templates_with_numeric_and_named_indices() {
        let metadata = [
            metadata("CSV/ABL.CSV", "0,C sense\n1,Technique\n"),
            metadata("CSV/BASE.CSV", "0,Health\n"),
        ]
        .concat();
        let templates = character_templates(
            "CSV/Chara42.csv",
            "NO,1\nNAME,SubjectA\nCALLNAME,SubjectA\nBASE,Health,2000\nABL,Technique,3\nCSTR,0,hello\nENDCHR,1\n",
            &name_indices(&metadata),
        );
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].no, 1);
        assert_eq!(templates[0].csv_no, 42);
        assert!(!templates[0].special);
        assert!(templates[0].values.iter().any(|value| {
            value.name == "NAME" && value.value == Some(InitialValue::String("SubjectA".into()))
        }));
        assert!(templates[0].values.iter().any(|value| {
            value.name == "MAXBASE"
                && value.indices == [0]
                && value.value == Some(InitialValue::Int(2_000))
        }));
        assert!(templates[0].values.iter().any(|value| {
            value.name == "ABL" && value.indices == [1] && value.value == Some(InitialValue::Int(3))
        }));
    }

    #[test]
    fn preserves_whitespace_in_named_indices_and_trims_numeric_indices() {
        let metadata = metadata("CSV/ABL.CSV", "0,  Ability  \n");
        let templates = character_templates(
            "CSV/Chara42.csv",
            "NO,1\nABL,  Ability  ,3\nABL,  0  ,4\nENDCHR\n",
            &name_indices(&metadata),
        );
        let values = &templates[0].values;
        assert!(values.iter().any(|value| {
            value.name == "ABL" && value.indices == [0] && value.value == Some(InitialValue::Int(3))
        }));
        assert!(values.iter().any(|value| {
            value.name == "ABL" && value.indices == [0] && value.value == Some(InitialValue::Int(4))
        }));
    }

    #[test]
    fn splits_character_template_blocks() {
        let templates = character_templates(
            "CSV/Chara42.csv",
            "NO,1\nNAME,First\nENDCHR\nNO,2\nNAME,Second\nENDCHAR\n",
            &HashMap::new(),
        );
        assert_eq!(templates.len(), 2);
        assert_eq!(templates[0].no, 1);
        assert_eq!(templates[1].no, 2);
        assert!(templates[0].values.iter().any(|value| {
            value.name == "NAME" && value.value == Some(InitialValue::String("First".into()))
        }));
        assert!(templates[1].values.iter().any(|value| {
            value.name == "NAME" && value.value == Some(InitialValue::String("Second".into()))
        }));
        assert!(
            !templates[0]
                .values
                .iter()
                .any(|value| { value.value == Some(InitialValue::String("Second".into())) })
        );
    }

    #[test]
    fn parses_character_integer_comments_without_changing_omitted_defaults() {
        let names = name_indices(&metadata("CSV/EQUIP.CSV", "10,Weapon\n11,Gun\n12,Body\n"));
        let templates = character_templates(
            "CSV/Chara0.csv",
            "NO,0\nEQUIP,Weapon,2000;Attack knife\nEQUIP,Gun\nEQUIP,Body,invalid\nENDCHR\n",
            &names,
        );
        let values = &templates[0].values;
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [10]
                && value.value == Some(InitialValue::Int(2_000))
        }));
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [11]
                && value.value == Some(InitialValue::Int(1))
        }));
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [12]
                && value.value == Some(InitialValue::Int(1))
        }));
    }

    #[test]
    fn parses_character_integer_radix_and_exponent_forms() {
        let templates = character_templates(
            "CSV/Chara0.csv",
            "NO,0\nCFLAG,0x0,0x7\nABL,0b1,2e1\nEQUIP,2e1,0b10\nEQUIP,0x+1,3\nEQUIP,3,2e1suffix\nENDCHR\n",
            &HashMap::new(),
        );
        let values = &templates[0].values;
        assert!(values.iter().any(|value| {
            value.name == "CFLAG"
                && value.indices == [0]
                && value.value == Some(InitialValue::Int(7))
        }));
        assert!(values.iter().any(|value| {
            value.name == "ABL"
                && value.indices == [1]
                && value.value == Some(InitialValue::Int(20))
        }));
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [20]
                && value.value == Some(InitialValue::Int(2))
        }));
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [1]
                && value.value == Some(InitialValue::Int(3))
        }));
        assert!(values.iter().any(|value| {
            value.name == "EQUIP"
                && value.indices == [3]
                && value.value == Some(InitialValue::Int(20))
        }));
        assert!(templates[0].special);
        assert_eq!(super::parse_character_integer("-12"), Some(-12));
        assert_eq!(super::parse_character_integer(" 254_설명 "), Some(254));
        assert_eq!(super::parse_character_integer("invalid"), None);
        assert_eq!(
            super::parse_character_integer("-9223372036854775808"),
            Some(i64::MIN)
        );
    }

    #[test]
    fn character_indices_accept_numeric_prefixes_before_named_indices() {
        let names = name_indices(&metadata("CSV/ABL.CSV", "8,1_annotated\n5,Bravery\n"));
        let templates = character_templates(
            "CSV/Chara0.csv",
            "NO,0\nABL,1_annotated,9\nABL,Bravery,3\nABL,missing,7\nENDCHR\n",
            &names,
        );
        let values = &templates[0].values;
        assert!(values.iter().any(|value| {
            value.name == "ABL" && value.indices == [1] && value.value == Some(InitialValue::Int(9))
        }));
        assert!(values.iter().any(|value| {
            value.name == "ABL" && value.indices == [5] && value.value == Some(InitialValue::Int(3))
        }));
        assert_eq!(values.len(), 2);
    }

    #[test]
    fn character_template_special_marker_uses_last_duplicate_value() {
        let templates = character_templates(
            "CSV/Chara0.csv",
            "NO,0\nCFLAG,0,7\nCFLAG,0,0\nENDCHR\n",
            &HashMap::new(),
        );
        assert!(!templates[0].special);
        assert_eq!(
            templates[0]
                .values
                .iter()
                .filter(|value| value.name == "CFLAG" && value.indices == [0])
                .count(),
            2
        );
    }

    #[test]
    fn identifies_sp_character_templates_from_cflag_zero() {
        let names = name_indices(&metadata("CFLAG.csv", "0,SP\n"));
        let templates = character_templates(
            "Chara10.csv",
            "NO,10\nNAME,Special\nCFLAG,SP,1\nENDCHR\n",
            &names,
        );
        assert_eq!(templates.len(), 1);
        assert!(templates[0].special);
    }

    #[test]
    fn applies_alias_files_after_canonical_csv_names() {
        let metadata = metadata("CSV/ABL.CSV", "0,C sense\n1,Technique\n");
        let mut names = name_indices(&metadata);
        apply_aliases(
            "CSV/ABL.als",
            "1,Skill\n0,Technique\n2,Future\n-1,Invalid\nbad,Ignored\n",
            &mut names,
        );
        let table = &names["ABLNAME"];
        assert_eq!(table["C sense"], 0);
        assert_eq!(table["Technique"], 1);
        assert_eq!(table["Skill"], 1);
        assert_eq!(table["Future"], 2);
        assert!(!table.contains_key("Invalid"));
        assert!(!table.contains_key("Ignored"));

        let templates =
            character_templates("CSV/Chara1.csv", "NO,1\nABL,Skill,3\nENDCHR\n", &names);
        assert_eq!(templates[0].values[0].indices, [1]);
    }

    #[test]
    fn loads_alias_files_when_rename_substitution_is_disabled() {
        let bundle = prepare(
            ProgramBundle::default(),
            vec![
                ProjectFile {
                    path: "CSV/ABL.csv".into(),
                    text: "0,Power\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/ABL.als".into(),
                    text: "0,Skill\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/_Rename.csv".into(),
                    text: "replacement,TOKEN\n".into(),
                    layer: 0,
                },
            ],
        )
        .unwrap();
        assert!(
            bundle
                .index_names
                .iter()
                .any(|entry| entry.name == "Skill" && entry.index == 0)
        );
        assert!(bundle.renames.is_empty());
    }

    #[test]
    fn creates_script_and_erd_index_name_tables() {
        let metadata = metadata("ABL.csv", "0,C sense\n1,Technique\n");
        let mut names = name_indices(&metadata);
        apply_aliases("ABL.als", "1,Skill\n", &mut names);
        let script = script_index_names(&names);
        assert_eq!(
            script
                .iter()
                .map(|entry| (entry.name.as_str(), entry.index))
                .collect::<Vec<_>>(),
            [("C sense", 0), ("Skill", 1), ("Technique", 1)]
        );
        assert!(script.iter().any(|entry| {
            entry.variable == "ABL"
                && entry.dimension == 0
                && entry.name == "Skill"
                && entry.index == 1
        }));

        let erd = erd_index_names("ERB/CUSTOM@2.erd", "0,First\n2,Last\n");
        assert_eq!(erd.len(), 2);
        assert_eq!(erd[0].variable, "CUSTOM");
        assert_eq!(erd[0].dimension, 1);
        assert_eq!(erd[1].name, "Last");
        assert_eq!(erd[1].index, 2);

        let csv = erd_index_names("CSV/CUSTOM.csv", "1,Middle\n");
        assert_eq!(csv[0].variable, "CUSTOM");
        assert_eq!(csv[0].name, "Middle");
        assert!(erd_index_names("CSV/ABL.csv", "0,Not custom\n").is_empty());
        assert!(erd_index_names("CSV/ABL_TR.csv", "0,Not an index\n").is_empty());
        let translation_named_custom = erd_index_names("CSV/CUSTOM_TR.csv", "2,Custom\n");
        assert_eq!(translation_named_custom[0].variable, "CUSTOM_TR");
        assert_eq!(translation_named_custom[0].name, "Custom");
    }

    #[test]
    fn parses_source_renames_and_escaped_commas() {
        let values = renames(
            "CSV/_Rename.csv",
            "0,시간대:낮\nFLAG:1\\,2,복합\n1,ignored,extra\nignored\n",
        );
        assert_eq!(values.len(), 2);
        assert!(
            values
                .iter()
                .any(|entry| { entry.key == "[[시간대:낮]]" && entry.value == "0" })
        );
        assert!(
            values
                .iter()
                .any(|entry| { entry.key == "[[복합]]" && entry.value == r"FLAG:1\,2" })
        );
    }

    #[test]
    fn renames_keep_empty_fields_when_the_row_has_two_fields() {
        let values = renames("CSV/_Rename.csv", ",empty-replacement\nempty-alias,\n");
        assert_eq!(values.len(), 2);
        assert!(
            values
                .iter()
                .any(|entry| entry.key == "[[empty-replacement]]" && entry.value.is_empty())
        );
        assert!(
            values
                .iter()
                .any(|entry| entry.key == "[[]]" && entry.value == "empty-alias")
        );
    }

    #[test]
    fn applies_replace_settings_without_destroying_defaults() {
        let mut config = ProjectConfig::default();
        apply_replace(
            "CSV/_Replace.csv",
            "\u{feff}; comment\nお金の単位,원\n単位の位置,後\nDRAWLINE文字,=\nBAR文字1,▅\nEXPLVの初期値,0/2/8\nPALAMLVの初期値,0/50/250\nPBANDの初期値,7\n汚れの初期値,0/1/2\n",
            &mut config,
        );
        assert_eq!(config.money_label, "원");
        assert!(!config.money_first);
        assert_eq!(config.draw_line_string, "=");
        assert_eq!(config.bar_char1, '▅');
        assert_eq!(config.exp_levels, [0, 2, 8]);
        assert_eq!(config.palam_levels, [0, 50, 250]);
        assert_eq!(config.pband_default, 7);
        assert_eq!(config.stain_default, [0, 1, 2]);
        assert_eq!(config.title_menu_string0, "最初からはじめる");
    }

    #[test]
    fn preserves_config_integer_widths() {
        let mut config = ProjectConfig::default();
        apply_config(
            "Search subfolders:2147483648\nWindow height:2147483648\n",
            &mut config,
        );
        assert!(!config.runtime_flag("SearchSubdirectory"));
        assert!(!config.runtime_values.contains_key("WindowY"));

        apply_config(
            "Search subfolders:2147483647\nWindow height:2147483647\n",
            &mut config,
        );
        assert!(config.runtime_flag("SearchSubdirectory"));
        assert_eq!(
            config.runtime_values.get("WindowY"),
            Some(&brera_core::ProjectConfigValue::Int(2147483647))
        );
        apply_config("Window height:-2147483649\n", &mut config);
        assert_eq!(
            config.runtime_values.get("WindowY"),
            Some(&brera_core::ProjectConfigValue::Int(2147483647))
        );

        apply_config("Latest identify code:9223372036854775807\n", &mut config);
        assert_eq!(
            config.runtime_values.get("LastKey"),
            Some(&brera_core::ProjectConfigValue::Int(9223372036854775807))
        );
        apply_replace(
            "CSV/_Replace.csv",
            "PBANDの初期値,9223372036854775807\n",
            &mut config,
        );
        assert_eq!(config.pband_default, 9223372036854775807);
    }

    #[test]
    fn rejects_out_of_range_bar_characters() {
        let mut config = ProjectConfig::default();
        apply_replace("CSV/_Replace.csv", "BAR文字1,#\nBAR文字2,_\n", &mut config);
        assert_eq!(config.bar_char1, '#');
        assert_eq!(config.bar_char2, '_');

        apply_replace(
            "CSV/_Replace.csv",
            "BAR文字1,😀\nBAR文字2,🟩\n",
            &mut config,
        );
        assert_eq!(config.bar_char1, '#');
        assert_eq!(config.bar_char2, '_');
        assert!(!config.runtime_values.contains_key("BarChar1"));
        assert!(!config.runtime_values.contains_key("BarChar2"));
    }

    #[test]
    fn parses_and_merges_varext_storage_classes() {
        let first = extended_data(
            "CSV/VarExt.csv",
            "\u{feff}; comment\nSAVE_MAPS,save,shared\nGLOBAL_MAPS,global-map\nSTATIC_MAPS,static-map\nSAVE_XMLS,save-xml\nGLOBAL_XMLS,global-xml\nSTATIC_XMLS,static-xml\nSAVE_DTS,save-dt\nGLOBAL_DTS,global-dt\nSTATIC_DTS,static-dt\n",
        );
        assert_eq!(first.save_maps, ["save", "shared"]);
        assert_eq!(first.global_maps, ["global-map"]);
        assert_eq!(first.static_maps, ["static-map"]);
        assert_eq!(first.save_xmls, ["save-xml"]);
        assert_eq!(first.global_xmls, ["global-xml"]);
        assert_eq!(first.static_xmls, ["static-xml"]);
        assert_eq!(first.save_data_tables, ["save-dt"]);
        assert_eq!(first.global_data_tables, ["global-dt"]);
        assert_eq!(first.static_data_tables, ["static-dt"]);

        assert_eq!(
            extended_data("CSV/VarExt.csv", "SAVE_MAPS,,map, ,\n").save_maps,
            ["map"]
        );

        let mut merged = first;
        merged.merge(extended_data(
            "CSV/addons/VarExtPatch.CSV",
            "save_maps,shared,other\nGLOBAL_DTS,global-dt,other-dt\nUNKNOWN,ignored\n",
        ));
        assert_eq!(merged.save_maps, ["save", "shared", "other"]);
        assert_eq!(merged.global_data_tables, ["global-dt", "other-dt"]);
        assert_eq!(
            extended_data("CSV/NotVarExt.csv", "SAVE_MAPS,ignored\n"),
            ExtendedDataConfig::default()
        );
    }

    #[test]
    fn applies_layered_runtime_config_semantics() {
        let mut config = ProjectConfig::default();
        apply_config(
            "\u{feff}文字色:1,2,3\n背景色:4,5,6\n選択中文字色:7,8,9\nフォント名:Test Mono\n_Rename.csvを利用する:YES\n_Replace.csvを利用する:NO\n内部で使用する東アジア言語:KOREAN\nSPキャラを使用する:YES\nERD機能を利用する:NO\nVARSIZEの次元指定をERD機能に合わせる:YES\nUPDATECHECKを許可しない:YES\n表示するセーブデータ数:40\nオートセーブを行なう:NO\nセーブデータをsavフォルダ内に作成する:YES\nSystemSaveInBinary:YES\nSystemSaveInUTF8:YES\nUSELAZYLOADING:YES\nLOADTEXTとSAVETEXTで使える拡張子:txt, json,log\nPRINTCを並べる数:4\nPRINTCの文字数:18\nONEINPUT系命令でマウスによる2文字以上の入力を許可する:YES\n",
            &mut config,
        );
        assert_eq!(config.foreground_color, 0x010203);
        assert_eq!(config.background_color, 0x040506);
        assert_eq!(config.focus_color, 0x070809);
        assert_eq!(config.font_name, "Test Mono");
        assert!(config.use_rename);
        assert!(!config.use_replace);
        assert_eq!(config.east_asian_language, EastAsianLanguage::Korean);
        assert!(config.sp_characters);
        assert!(!config.use_erd);
        assert!(config.varsize_erd);
        assert!(config.forbid_update_check);
        assert_eq!(config.save_data_count, 40);
        assert!(!config.auto_save);
        assert!(config.use_save_folder);
        assert!(config.system_save_in_binary);
        assert!(config.system_save_in_utf8);
        assert!(config.use_lazy_loading);
        assert_eq!(config.valid_extensions, ["txt", "json", "log"]);
        assert_eq!(config.print_c_per_line, 4);
        assert_eq!(config.print_c_length, 18);
        assert!(config.allow_long_input_by_mouse);
        apply_config(
            "Window height:720\nDrawing interface:graphics\nClipboard- Replace <> with this:<br>\nAutoSave:NO\n",
            &mut config,
        );
        apply_debug_config("Debug window width:640\n", &mut config);
        assert_eq!(
            config.runtime_values.get("WindowY"),
            Some(&brera_core::ProjectConfigValue::Int(720))
        );
        assert_eq!(
            config.runtime_values.get("TextDrawingMode"),
            Some(&brera_core::ProjectConfigValue::String("GRAPHICS".into()))
        );
        assert_eq!(
            config.runtime_values.get("CBReplaceTags"),
            Some(&brera_core::ProjectConfigValue::String("<br>".into()))
        );
        assert_eq!(
            config.runtime_values.get("DebugWindowWidth"),
            Some(&brera_core::ProjectConfigValue::Int(640))
        );
        assert!(!config.auto_save);

        apply_config(
            "Use _Rename.csv file:NO\nDefault ANSI encoding:CHINESE_HANT\nAllow SP characters:NO\nSave data count per page:100\nMake autosaves:YES\nUse sav folder:NO\nValid extensions for LOADTEXT and SAVETEXT:txt,csv\nItems per line for PRINTC:5\nNumber of Item characters for PRINTC:20\n",
            &mut config,
        );
        assert!(!config.use_rename);
        assert_eq!(config.east_asian_language, EastAsianLanguage::ChineseHant);
        assert!(!config.sp_characters);
        assert_eq!(config.save_data_count, 80);
        assert!(config.auto_save);
        assert!(!config.use_save_folder);
        assert_eq!(config.valid_extensions, ["txt", "csv"]);
        assert_eq!(config.print_c_per_line, 5);
        assert_eq!(config.print_c_length, 20);

        apply_config("Save data count per page:1\n", &mut config);
        assert_eq!(config.save_data_count, 20);

        apply_config("Default ANSI encoding:KOREAN\n", &mut config);
        apply_config("Default ANSI encoding:BOGUS\n", &mut config);
        assert_eq!(config.east_asian_language, EastAsianLanguage::Korean);
        let extensions = config.valid_extensions.clone();
        apply_config("Valid extensions for LOADTEXT and SAVETEXT:\n", &mut config);
        assert_eq!(config.valid_extensions, extensions);
    }

    #[test]
    fn accepts_numeric_use_language_values() {
        for (value, expected) in [
            ("0", EastAsianLanguage::Japanese),
            ("1", EastAsianLanguage::Korean),
            ("2", EastAsianLanguage::ChineseHans),
            ("3", EastAsianLanguage::ChineseHant),
            ("+1", EastAsianLanguage::Korean),
            ("02", EastAsianLanguage::ChineseHans),
        ] {
            let mut config = ProjectConfig::default();
            apply_config(&format!("Default ANSI encoding:{value}\n"), &mut config);
            assert_eq!(config.east_asian_language, expected);
        }
    }

    #[test]
    fn canonicalizes_legacy_drawline_compatibility_config() {
        let mut config = ProjectConfig::default();
        apply_config(
            "CompatiDRAWLINE:YES\nCompatiLinefeedAs1739:NO\n",
            &mut config,
        );
        assert_eq!(
            config.runtime_values.get("CompatiLinefeedAs1739"),
            Some(&brera_core::ProjectConfigValue::Int(0))
        );
        assert!(!config.runtime_values.contains_key("CompatiDRAWLINE"));

        apply_config(
            "CompatiLinefeedAs1739:NO\nCompatiDRAWLINE:YES\n",
            &mut config,
        );
        assert_eq!(
            config.runtime_values.get("CompatiLinefeedAs1739"),
            Some(&brera_core::ProjectConfigValue::Int(1))
        );

        let high_legacy = resolve_project_config(
            None,
            &[
                ProjectFile {
                    path: "emuera.config".into(),
                    text: "CompatiLinefeedAs1739:NO\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "emuera.config".into(),
                    text: "CompatiDRAWLINE:YES\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert_eq!(
            high_legacy.runtime_values.get("CompatiLinefeedAs1739"),
            Some(&brera_core::ProjectConfigValue::Int(1))
        );
        let high_canonical = resolve_project_config(
            None,
            &[
                ProjectFile {
                    path: "emuera.config".into(),
                    text: "CompatiDRAWLINE:YES\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "emuera.config".into(),
                    text: "CompatiLinefeedAs1739:NO\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert_eq!(
            high_canonical.runtime_values.get("CompatiLinefeedAs1739"),
            Some(&brera_core::ProjectConfigValue::Int(0))
        );
    }

    #[test]
    fn resolves_runtime_config_only_from_emura_paths_with_legacy_csv_fallbacks() {
        let files = [
            ProjectFile {
                path: "csv/default.config".into(),
                text: "Search subfolders:YES\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "csv/_default.config".into(),
                text: "Search subfolders:NO\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "emuera.config".into(),
                text: "Search subfolders:YES\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "csv/fixed.config".into(),
                text: "Sort filenames:YES\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "csv/_fixed.config".into(),
                text: "Sort filenames:NO\n".into(),
                layer: 0,
            },
            ProjectFile {
                path: "extra/emuera.config".into(),
                text: "Search subfolders:NO\n".into(),
                layer: 0,
            },
        ];
        let config = resolve_project_config(None, &files).unwrap();
        assert!(config.runtime_flag("SearchSubdirectory"));
        assert!(!config.runtime_flag("SortWithFilename"));

        let canonical_default_wins =
            resolve_project_config(None, &[files[0].clone(), files[1].clone()]).unwrap();
        assert!(!canonical_default_wins.runtime_flag("SearchSubdirectory"));
        let nested_config_is_ignored = resolve_project_config(None, &[files[5].clone()]).unwrap();
        assert!(!nested_config_is_ignored.runtime_flag("SearchSubdirectory"));

        let fallback = resolve_project_config(None, &[files[0].clone(), files[3].clone()]).unwrap();
        assert!(fallback.runtime_flag("SearchSubdirectory"));
        assert!(fallback.runtime_flag("SortWithFilename"));
    }

    #[test]
    fn exact_runtime_config_paths_win_over_reversed_case_aliases() {
        let file = |path: &str, text: &str, layer| ProjectFile {
            path: path.into(),
            text: text.into(),
            layer,
        };
        let canonical = resolve_project_config(
            None,
            &[
                file("CSV/_DEFAULT.CONFIG", "Search subfolders:NO\n", 0),
                file("csv/_default.config", "Search subfolders:YES\n", 0),
            ],
        )
        .unwrap();
        assert!(canonical.runtime_flag("SearchSubdirectory"));

        let fallback = resolve_project_config(
            None,
            &[
                file("CSV/DEFAULT.CONFIG", "Search subfolders:NO\n", 0),
                file("csv/default.config", "Search subfolders:YES\n", 0),
            ],
        )
        .unwrap();
        assert!(fallback.runtime_flag("SearchSubdirectory"));
    }

    #[test]
    fn rejects_ambiguous_runtime_config_aliases_without_a_canonical_path() {
        let error = resolve_project_config(
            None,
            &[
                ProjectFile {
                    path: "CSV/DEFAULT.CONFIG".into(),
                    text: "Search subfolders:YES\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "csv/Default.Config".into(),
                    text: "Search subfolders:NO\n".into(),
                    layer: 0,
                },
            ],
        )
        .unwrap_err();
        assert!(error.contains("ambiguous runtime config aliases"));
    }

    #[test]
    fn higher_source_layer_can_override_an_exact_lower_config_path() {
        let config = resolve_project_config(
            None,
            &[
                ProjectFile {
                    path: "csv/_default.config".into(),
                    text: "Search subfolders:NO\n".into(),
                    layer: 0,
                },
                ProjectFile {
                    path: "CSV/_DEFAULT.CONFIG".into(),
                    text: "Search subfolders:YES\n".into(),
                    layer: 1,
                },
            ],
        )
        .unwrap();
        assert!(config.runtime_flag("SearchSubdirectory"));
    }

    #[test]
    fn configuration_fallback_is_selected_within_each_source_layer() {
        let file = |path: &str, text: &str, layer| ProjectFile {
            path: path.into(),
            text: text.into(),
            layer,
        };
        let lower = file("csv/_fixed.config", "Search subfolders:NO\n", 0);
        let upper = file("csv/fixed.config", "Search subfolders:YES\n", 1);
        let config = resolve_project_config(None, &[lower.clone(), upper.clone()]).unwrap();
        assert!(config.runtime_flag("SearchSubdirectory"));

        let upper_canonical = file("csv/_fixed.config", "Search subfolders:NO\n", 1);
        let config = resolve_project_config(None, &[lower, upper, upper_canonical]).unwrap();
        assert!(!config.runtime_flag("SearchSubdirectory"));
    }

    #[test]
    fn filename_sort_breaks_case_equal_data_path_ties() {
        let source = |path: &str, text: &str| ProjectFile {
            path: path.into(),
            text: text.into(),
            layer: 0,
        };
        let config = source("emuera.config", "Sort filenames:YES\n");
        let lower = source("csv/Chara1.csv", "NO,1\nNAME,One\nENDCHR\n");
        let upper = source("CSV/Chara1.csv", "NO,1\nNAME,One\nCALLNAME,Two\nENDCHR\n");
        for files in [
            vec![config.clone(), lower.clone(), upper.clone()],
            vec![config.clone(), upper.clone(), lower.clone()],
        ] {
            let bundle = prepare(ProgramBundle::default(), files).unwrap();
            assert_eq!(bundle.character_templates.len(), 1);
            assert_eq!(bundle.character_templates[0].values.len(), 2);
        }

        let unsorted = source("emuera.config", "Sort filenames:NO\n");
        let bundle = prepare(ProgramBundle::default(), vec![unsorted, lower, upper]).unwrap();
        assert_eq!(bundle.character_templates[0].values.len(), 1);
    }
}
