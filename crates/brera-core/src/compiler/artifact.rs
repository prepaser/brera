use crate::{CompatibilityProfile, ProgramSource};
use xxhash_rust::xxh3::Xxh3;

pub(crate) struct SourceFingerprint {
    pub(crate) path: String,
    pub(crate) layer: i32,
    pub(crate) bytes: u64,
    pub(crate) hash: u64,
}

pub(super) struct ProjectIdentity<'a> {
    pub(super) initial_variables: &'a [crate::BundleVariable],
    pub(super) character_templates: &'a [crate::CharacterTemplate],
    pub(super) index_names: &'a [crate::IndexName],
    pub(super) extended_data: &'a crate::ExtendedDataConfig,
    pub(super) translations: &'a crate::TranslationTables,
    pub(super) renames: &'a [crate::SourceRename],
    pub(super) hotkey_source: Option<&'a ProgramSource>,
    pub(super) gamebase_version_defined: bool,
}

pub(super) fn program_id_from_fingerprints(
    semantic_mode: u8,
    sources: &[SourceFingerprint],
    identity: ProjectIdentity<'_>,
    project_config: &crate::ProjectConfig,
) -> u64 {
    let mut hash = Xxh3::new();
    hash_bytes(&mut hash, &crate::COMPILER_SEMANTIC_VERSION.to_le_bytes());
    hash_byte(&mut hash, semantic_mode);
    hash_len(&mut hash, sources.len());
    for source in sources {
        hash_string(&mut hash, &source.path);
        hash_bytes(&mut hash, &source.layer.to_le_bytes());
        hash_bytes(&mut hash, &source.bytes.to_le_bytes());
        hash_bytes(&mut hash, &source.hash.to_le_bytes());
    }
    hash_project_identity(&mut hash, identity, project_config);
    hash.digest()
}

fn hash_project_identity(
    hash: &mut Xxh3,
    identity: ProjectIdentity<'_>,
    project_config: &crate::ProjectConfig,
) {
    hash_len(hash, identity.initial_variables.len());
    for variable in identity.initial_variables {
        hash_bundle_variable(hash, variable);
    }
    hash_len(hash, identity.character_templates.len());
    for template in identity.character_templates {
        hash_bytes(hash, &template.no.to_le_bytes());
        hash_bytes(hash, &template.csv_no.to_le_bytes());
        hash_byte(hash, u8::from(template.special));
        hash_len(hash, template.values.len());
        for variable in &template.values {
            hash_bundle_variable(hash, variable);
        }
    }
    hash_len(hash, identity.index_names.len());
    for entry in identity.index_names {
        hash_string(hash, &entry.variable);
        hash_bytes(hash, &entry.dimension.to_le_bytes());
        hash_string(hash, &entry.name);
        hash_bytes(hash, &entry.index.to_le_bytes());
        let origin = super::index_name_origin(entry, project_config);
        hash_byte(
            hash,
            match origin {
                super::IndexNameOrigin::Ignored => 0,
                super::IndexNameOrigin::Primary => 1,
                super::IndexNameOrigin::Erd => 2,
            },
        );
        let erd_file = origin == super::IndexNameOrigin::Erd
            && crate::project_data_format(&entry.source)
                .is_some_and(|format| format.id == "erd-index");
        hash_byte(hash, u8::from(erd_file));
        if erd_file {
            let filename = entry
                .source
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&entry.source);
            let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
            hash_string(hash, &crate::identifier::key_preserving_whitespace(stem));
        }
    }
    for values in [
        &identity.extended_data.save_maps,
        &identity.extended_data.global_maps,
        &identity.extended_data.static_maps,
        &identity.extended_data.save_xmls,
        &identity.extended_data.global_xmls,
        &identity.extended_data.static_xmls,
        &identity.extended_data.save_data_tables,
        &identity.extended_data.global_data_tables,
        &identity.extended_data.static_data_tables,
    ] {
        hash_len(hash, values.len());
        for value in values {
            hash_string(hash, value);
        }
    }
    hash_len(hash, identity.renames.len());
    for rename in identity.renames {
        hash_string(hash, &rename.key);
        hash_string(hash, &rename.value);
    }
    match identity.hotkey_source {
        Some(source) => {
            hash_byte(hash, 1);
            hash_string(hash, &source.path);
            hash_string(hash, &source.text);
            hash_bytes(hash, &source.layer.to_le_bytes());
        }
        None => hash_byte(hash, 0),
    }
    hash_byte(hash, u8::from(identity.gamebase_version_defined));
    hash_bytes(hash, &project_config_bytes(project_config));
    hash_translations(hash, identity.translations);
}

fn hash_translations(hash: &mut Xxh3, translations: &crate::TranslationTables) {
    hash_byte(hash, u8::from(translations.param_names));
    hash_len(hash, translations.tables.len());
    for (name, rows) in &translations.tables {
        hash_string(hash, name);
        hash_len(hash, rows.len());
        for (key, value) in rows {
            hash_string(hash, key);
            hash_string(hash, value);
        }
    }
    hash_len(hash, translations.characters.len());
    for (id, character) in &translations.characters {
        hash_bytes(hash, &id.to_le_bytes());
        for value in [
            &character.name,
            &character.callname,
            &character.nickname,
            &character.mastername,
        ] {
            hash_string(hash, value);
        }
        hash_len(hash, character.cstr.len());
        for (index, value) in &character.cstr {
            hash_bytes(hash, &index.to_le_bytes());
            hash_string(hash, value);
        }
    }
}

fn hash_bundle_variable(hash: &mut Xxh3, variable: &crate::BundleVariable) {
    hash_string(hash, &variable.name);
    hash_len(hash, variable.indices.len());
    for value in &variable.indices {
        hash_bytes(hash, &value.to_le_bytes());
    }
    match &variable.dimensions {
        Some(dimensions) => {
            hash_byte(hash, 1);
            hash_len(hash, dimensions.len());
            for value in dimensions {
                hash_bytes(hash, &value.to_le_bytes());
            }
        }
        None => hash_byte(hash, 0),
    }
    hash_byte(hash, u8::from(variable.forbidden));
    hash_initial_value(hash, variable.value.as_ref());
}

fn hash_initial_value(hash: &mut Xxh3, value: Option<&crate::InitialValue>) {
    match value {
        None => hash_byte(hash, 0),
        Some(crate::InitialValue::Int(value)) => {
            hash_byte(hash, 1);
            hash_bytes(hash, &value.to_le_bytes());
        }
        Some(crate::InitialValue::String(value)) => {
            hash_byte(hash, 2);
            hash_string(hash, value);
        }
    }
}

fn hash_len(hash: &mut Xxh3, length: usize) {
    hash_bytes(hash, &(length as u64).to_le_bytes());
}

fn hash_string(hash: &mut Xxh3, value: &str) {
    hash_len(hash, value.len());
    hash_bytes(hash, value.as_bytes());
}

fn hash_bytes(hash: &mut Xxh3, bytes: &[u8]) {
    hash.update(bytes);
}

fn hash_byte(hash: &mut Xxh3, byte: u8) {
    hash.update(&[byte]);
}

pub fn program_bundle_id(bundle: &crate::ProgramBundle) -> u64 {
    let config = bundle.project_config.clone().unwrap_or_default();
    let mut sources = bundle.sources.clone();
    crate::frontend::sort_sources_with_policy(
        &mut sources,
        config.runtime_flag("SortWithFilename"),
    );
    let dispositions = super::source_dispositions(
        sources
            .iter()
            .map(|source| (source.layer, source.path.as_str())),
        config.use_lazy_loading,
    );
    let mut selected = Vec::with_capacity(sources.len());
    let mut hotkey_source = None;
    for (source, disposition) in sources.into_iter().zip(dispositions) {
        match disposition {
            super::SourceDisposition::Compile => selected.push(source),
            super::SourceDisposition::Hotkey => hotkey_source = Some(source),
            super::SourceDisposition::HotkeyAlias => {}
            super::SourceDisposition::ShadowedCompanion => {}
        }
    }
    let sources = selected;
    let mut initial_variables = config_initial_variables(&config);
    initial_variables.extend(bundle.initial_variables.iter().cloned());
    let fingerprints = sources
        .iter()
        .map(|source| SourceFingerprint {
            path: source.path.clone(),
            layer: source.layer,
            bytes: source.text.len() as u64,
            hash: xxhash_rust::xxh3::xxh3_64(source.text.as_bytes()),
        })
        .collect::<Vec<_>>();
    program_id_from_fingerprints(
        semantic_mode(bundle.profile, bundle.debug_mode),
        &fingerprints,
        ProjectIdentity {
            initial_variables: &initial_variables,
            character_templates: &bundle.character_templates,
            index_names: &bundle.index_names,
            extended_data: &bundle.extended_data,
            translations: &bundle.translations,
            renames: &bundle.renames,
            hotkey_source: hotkey_source.as_ref(),
            gamebase_version_defined: bundle.gamebase_version_defined,
        },
        &config,
    )
}

pub(super) fn semantic_mode(profile: CompatibilityProfile, debug_mode: bool) -> u8 {
    debug_assert_eq!(profile, crate::DEFAULT_COMPATIBILITY_PROFILE);
    u8::from(debug_mode)
}

pub(super) fn config_initial_variables(
    config: &crate::ProjectConfig,
) -> Vec<crate::BundleVariable> {
    let mut variables = Vec::with_capacity(
        config.exp_levels.len() + config.palam_levels.len() + config.stain_default.len() + 4,
    );
    for (name, value) in [
        ("MONEYLABEL", &config.money_label),
        ("DRAWLINESTR", &config.draw_line_string),
    ] {
        variables.push(crate::BundleVariable {
            name: name.into(),
            indices: Vec::new(),
            value: Some(crate::InitialValue::String(value.clone())),
            dimensions: None,
            forbidden: false,
        });
    }
    variables.extend(config.exp_levels.iter().enumerate().map(|(index, value)| {
        crate::BundleVariable {
            name: "EXPLV".into(),
            indices: vec![index as i64],
            value: Some(crate::InitialValue::Int(*value)),
            dimensions: None,
            forbidden: false,
        }
    }));
    variables.extend(
        config
            .palam_levels
            .iter()
            .enumerate()
            .map(|(index, value)| crate::BundleVariable {
                name: "PALAMLV".into(),
                indices: vec![index as i64],
                value: Some(crate::InitialValue::Int(*value)),
                dimensions: None,
                forbidden: false,
            }),
    );
    variables.push(crate::BundleVariable {
        name: "PBAND".into(),
        indices: vec![0],
        value: Some(crate::InitialValue::Int(config.pband_default)),
        dimensions: None,
        forbidden: false,
    });
    variables
}

fn project_config_bytes(config: &crate::ProjectConfig) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [
        &config.font_name,
        &config.money_label,
        &config.load_label,
        &config.draw_line_string,
        &config.timeup_label,
        &config.title_menu_string0,
        &config.title_menu_string1,
    ] {
        bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }
    bytes.extend_from_slice(&config.foreground_color.to_le_bytes());
    bytes.extend_from_slice(&config.background_color.to_le_bytes());
    bytes.extend_from_slice(&config.focus_color.to_le_bytes());
    bytes.extend([
        u8::from(config.money_first),
        u8::from(config.sp_characters),
        u8::from(config.varsize_erd),
        config.east_asian_language as u8,
        u8::from(config.use_rename),
        u8::from(config.use_replace),
        u8::from(config.use_erd),
        u8::from(config.auto_save),
        u8::from(config.use_save_folder),
        u8::from(config.system_save_in_binary),
        u8::from(config.system_save_in_utf8),
        u8::from(config.forbid_update_check),
        u8::from(config.allow_long_input_by_mouse),
        u8::from(config.use_lazy_loading),
    ]);
    bytes.extend_from_slice(&(config.bar_char1 as u32).to_le_bytes());
    bytes.extend_from_slice(&(config.bar_char2 as u32).to_le_bytes());
    for value in [
        config.max_shop_item,
        config.com_able_default,
        config.pband_default,
        config.relation_default,
        config.save_data_count,
        config.print_c_per_line,
        config.print_c_length,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for values in [
        config.exp_levels.as_slice(),
        config.palam_levels.as_slice(),
        config.stain_default.as_slice(),
    ] {
        bytes.extend_from_slice(&(values.len() as u64).to_le_bytes());
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&(config.valid_extensions.len() as u64).to_le_bytes());
    for value in &config.valid_extensions {
        bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }
    bytes.extend_from_slice(&(config.runtime_values.len() as u64).to_le_bytes());
    for (key, value) in &config.runtime_values {
        bytes.extend_from_slice(&(key.len() as u64).to_le_bytes());
        bytes.extend_from_slice(key.as_bytes());
        match value {
            crate::ProjectConfigValue::Int(value) => {
                bytes.push(0);
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            crate::ProjectConfigValue::String(value) => {
                bytes.push(1);
                bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
                bytes.extend_from_slice(value.as_bytes());
            }
        }
    }
    bytes
}
