use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use brera_core::{CharacterTemplate, CharacterTranslation, InitialValue, TranslationTables};

const TABLES: &[&str] = &[
    "Abl", "Talent", "Exp", "Mark", "Palam", "Param", "Item", "Train", "Base", "Source", "Ex",
    "EQUIP", "TEQUIP", "Flag", "TFLAG", "Cflag", "Tcvar", "CSTR", "Stain", "Cdflag1", "Cdflag2",
    "Str", "TSTR", "SaveStr", "GLOBAL", "GLOBALS", "ALL",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranslationWarning {
    pub path: String,
    pub line: usize,
    pub message: String,
}

pub fn load<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(TranslationTables, Vec<TranslationWarning>), String> {
    load_with_layers(files.into_iter().map(|(path, text)| (path, text, 0)))
}

pub fn load_with_layers<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str, i32)>,
) -> Result<(TranslationTables, Vec<TranslationWarning>), String> {
    let mut effective_files: BTreeMap<String, (i32, &str, &str)> = BTreeMap::new();
    let mut seen_translation_layers = std::collections::HashSet::new();
    for (path, text, layer) in files {
        let key = normalized_path(path);
        let is_translation_path = is_translation_data_path(&key) || key == "csv/param.csv";
        if is_translation_path && !seen_translation_layers.insert((key.clone(), layer)) {
            return Err(format!(
                "duplicate translation file path in layer {layer}: {path:?}"
            ));
        }
        if let Some((previous_layer, _, _)) = effective_files.get(&key)
            && layer < *previous_layer
        {
            continue;
        }
        effective_files.insert(key, (layer, path, text));
    }

    let mut translations = TranslationTables {
        param_names: effective_files.contains_key("csv/param.csv"),
        ..TranslationTables::default()
    };
    for table in TABLES {
        let expected = format!("csv/{}_tr.csv", table.to_ascii_lowercase());
        let Some(&(_, path, source)) = effective_files.get(&expected) else {
            continue;
        };
        let rows = parse_name_table(path, source)?;
        translations.tables.insert((*table).into(), rows);
    }

    let mut warnings = Vec::new();
    for &(_, path, source) in effective_files.values() {
        if !is_character_translation_path(path) {
            continue;
        }
        load_character_file(path, source, &mut translations.characters, &mut warnings);
    }
    Ok((translations, warnings))
}

pub fn apply_character_templates(
    templates: &mut [CharacterTemplate],
    translations: &TranslationTables,
) {
    for template in templates {
        let Some(translation) = translations.characters.get(&template.no) else {
            continue;
        };
        for (name, value) in [
            ("NAME", translation.name.as_str()),
            ("CALLNAME", translation.callname.as_str()),
            ("NICKNAME", translation.nickname.as_str()),
            ("MASTERNAME", translation.mastername.as_str()),
        ] {
            for variable in template.values.iter_mut().filter(|variable| {
                variable.name.eq_ignore_ascii_case(name) && variable.indices.is_empty()
            }) {
                variable.value = Some(InitialValue::String(value.into()));
            }
        }
        for (index, value) in &translation.cstr {
            for variable in template.values.iter_mut().filter(|variable| {
                variable.name.eq_ignore_ascii_case("CSTR")
                    && variable.indices == [i64::from(*index)]
            }) {
                variable.value = Some(InitialValue::String(value.clone()));
            }
        }
    }
}

fn parse_name_table(path: &str, source: &str) -> Result<Vec<(String, String)>, String> {
    let mut rows = Vec::new();
    let mut keys = HashSet::new();
    let source = normalized_source(source);
    for (line_index, line) in source.lines().enumerate() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let line = line.split_once(';').map_or(line, |(content, _)| content);
        let mut fields = line.split(',');
        let key = fields.next().unwrap_or_default();
        let Some(value) = fields.next() else {
            return Err(format!(
                "{path}:{}: translation row must contain exactly one comma",
                line_index + 1
            ));
        };
        if fields.next().is_some() {
            return Err(format!(
                "{path}:{}: translation row must contain exactly one comma",
                line_index + 1
            ));
        }
        if !keys.insert(key.to_owned()) {
            return Err(format!(
                "{path}:{}: duplicate translation key {key:?}",
                line_index + 1
            ));
        }
        rows.push((key.to_owned(), value.to_owned()));
    }
    Ok(rows)
}

fn load_character_file(
    path: &str,
    source: &str,
    characters: &mut BTreeMap<i64, CharacterTranslation>,
    warnings: &mut Vec<TranslationWarning>,
) {
    let mut current: Option<(i64, CharacterTranslation)> = None;
    let source = normalized_source(source);
    for (line_index, line) in source.lines().enumerate() {
        let line = line.trim_start();
        if line.is_empty() {
            continue;
        }
        let fields = line.split(',').collect::<Vec<_>>();
        let warn = |message: String, warnings: &mut Vec<TranslationWarning>| {
            warnings.push(TranslationWarning {
                path: path.into(),
                line: line_index + 1,
                message,
            });
        };
        if fields.len() < 2 {
            warn(
                "character translation row must contain a comma".into(),
                warnings,
            );
            continue;
        }
        let label = fields[0];
        if label.is_empty() {
            warn(
                "character translation row starts with a comma".into(),
                warnings,
            );
            continue;
        }
        let label_upper = label.to_ascii_uppercase();
        if label_upper == "NO" || label == "番号" {
            if current.is_some() {
                warn("character number is already defined".into(), warnings);
                continue;
            }
            match fields[1].trim().parse::<i64>() {
                Ok(id) => current = Some((id, CharacterTranslation::default())),
                Err(_) => warn(
                    format!("character number {:?} is not an integer", fields[1]),
                    warnings,
                ),
            }
            continue;
        }
        if label_upper == "ENDCHR" || label_upper == "ENDCHAR" {
            if let Some((id, character)) = current.take() {
                if characters.contains_key(&id) {
                    warn(
                        format!("character number {id} is already defined"),
                        warnings,
                    );
                    continue;
                }
                characters.insert(id, character);
            }
            continue;
        }
        let Some((_, character)) = current.as_mut() else {
            warn("character data precedes its number".into(), warnings);
            continue;
        };
        match label_upper.as_str() {
            "NAME" => {
                character.name = fields[1].into();
            }
            "CALLNAME" => {
                character.callname = fields[1].into();
            }
            "NICKNAME" => {
                character.nickname = fields[1].into();
            }
            "MASTERNAME" => {
                character.mastername = fields[1].into();
            }
            "CSTR" => {
                if fields.len() < 3 {
                    warn("CSTR translation has no value field".into(), warnings);
                    continue;
                }
                let Ok(index) = fields[1].trim_end().parse::<i64>() else {
                    warn(
                        format!("CSTR index {:?} is not an integer", fields[1]),
                        warnings,
                    );
                    continue;
                };
                let Ok(index) = i32::try_from(index) else {
                    warn(
                        format!("CSTR index {index} is outside the signed 32-bit range"),
                        warnings,
                    );
                    continue;
                };
                if character.cstr.insert(index, fields[2].into()).is_some() {
                    warn(format!("CSTR index {index} is overwritten"), warnings);
                }
            }
            _ if label == "名前" => character.name = fields[1].into(),
            _ if label == "呼び名" => character.callname = fields[1].into(),
            _ if label == "あだ名" => character.nickname = fields[1].into(),
            _ if label == "主人の呼び方" => character.mastername = fields[1].into(),
            _ => warn(
                format!("unknown character translation field {label:?}"),
                warnings,
            ),
        }
    }
}

fn normalized_source(source: &str) -> Cow<'_, str> {
    let source = source.trim_start_matches('\u{feff}');
    if !source.contains('\r') {
        return Cow::Borrowed(source);
    }
    Cow::Owned(source.replace("\r\n", "\n").replace('\r', "\n"))
}

fn normalized_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

fn is_character_translation_path(path: &str) -> bool {
    let normalized = normalized_path(path);
    let mut parts = normalized.split('/');
    if parts.next() != Some("csv") {
        return false;
    }
    let Some(filename) = normalized.rsplit('/').next() else {
        return false;
    };
    filename.starts_with("trchara") && filename.ends_with(".csv")
}

fn is_translation_data_path(path: &str) -> bool {
    let normalized = normalized_path(path);
    let filename = normalized.rsplit('/').next().unwrap_or(&normalized);
    normalized.starts_with("csv/")
        && (is_character_translation_path(&normalized)
            || (filename.ends_with("_tr.csv") && filename.len() > "_tr.csv".len()))
}

#[cfg(test)]
mod tests {
    use super::{TABLES, apply_character_templates, load, load_with_layers};
    use brera_core::{BundleVariable, CharacterTemplate, InitialValue};

    #[test]
    fn name_tables_preserve_exact_keys_comments_and_order() {
        let (tables, warnings) = load([
            ("CSV/PARAM.CSV", ""),
            (
                "CSV/Param_TR.csv",
                "; ignored\n key , value ; comment\nsecond,translated\n",
            ),
        ])
        .unwrap();
        assert!(warnings.is_empty());
        assert!(tables.param_names);
        assert_eq!(
            tables.tables["Param"],
            vec![
                ("key ".to_owned(), " value ".to_owned()),
                ("second".to_owned(), "translated".to_owned()),
            ]
        );
        assert_eq!(tables.lookup_exact("Param", "key "), Some(" value "));
        assert_eq!(tables.lookup_exact("Param", "key"), None);
        assert_eq!(tables.lookup_exact("Palam", "key "), Some(" value "));
    }

    #[test]
    fn duplicate_and_extra_comma_name_rows_are_errors() {
        for source in ["key,value\nkey,other\n", "key,value,extra\n"] {
            assert!(load([("CSV/Abl_TR.csv", source)]).is_err());
        }
    }

    #[test]
    fn param_file_switches_palam_translation_to_param_table() {
        let files = [
            ("CSV/Palam_TR.csv", "Joy,palam\n"),
            ("CSV/Param_TR.csv", "Joy,param\n"),
        ];
        let (without_param, _) = load(files).unwrap();
        assert_eq!(without_param.lookup_exact("Palam", "Joy"), Some("palam"));
        let (with_param, _) = load([files[0], files[1], ("CSV/PARAM.CSV", "")]).unwrap();
        assert_eq!(with_param.lookup_exact("Palam", "Joy"), Some("param"));
        assert_eq!(with_param.lookup_exact("Param", "missing"), None);
    }

    #[test]
    fn case_colliding_translation_paths_are_rejected() {
        assert!(
            load([
                ("CSV/Abl_TR.csv", "key,value\n"),
                ("csv/abl_tr.csv", "other,value\n"),
            ])
            .is_err()
        );
    }

    #[test]
    fn higher_translation_layer_overrides_lower_layer() {
        let (tables, _) = load_with_layers([
            ("CSV/Abl_TR.csv", "key,lower\n", 0),
            ("csv/abl_tr.csv", "key,higher\n", 1),
        ])
        .unwrap();
        assert_eq!(tables.lookup_exact("Abl", "key"), Some("higher"));
    }

    #[test]
    fn same_translation_layer_duplicate_is_rejected() {
        let result = load_with_layers([
            ("CSV/Abl_TR.csv", "key,one\n", 1),
            ("csv/abl_tr.csv", "key,two\n", 1),
        ]);
        assert!(
            result
                .unwrap_err()
                .contains("duplicate translation file path")
        );
    }

    #[test]
    fn same_layer_duplicate_is_rejected_after_a_higher_layer() {
        let result = load_with_layers([
            ("CSV/Abl_TR.csv", "key,base\n", 0),
            ("CSV/Abl_TR.csv", "key,override\n", 1),
            ("csv/abl_tr.csv", "key,duplicate-base\n", 0),
        ]);
        assert!(
            result
                .unwrap_err()
                .contains("duplicate translation file path")
        );
    }

    #[test]
    fn only_fixed_anchor_tables_use_translation_file_classification() {
        for table in TABLES {
            let path = format!("CSV/{table}_TR.csv");
            assert_eq!(
                brera_core::project_data_format(&path).map(|format| format.id),
                Some("anchor-translation"),
                "{path}"
            );
        }
        assert_eq!(
            brera_core::project_data_format("CSV/Custom_TR.csv").map(|format| format.id),
            Some("erd-index")
        );
    }

    #[test]
    fn character_templates_use_anchor_overrides_and_keep_missing_cstr_values() {
        let (translations, _) = load([(
            "CSV/TRCHARA.csv",
            "NO,4\nNAME,\nCSTR,2,translated\nENDCHR,\n",
        )])
        .unwrap();
        let value = |name: &str, indices: &[i64], value: &str| BundleVariable {
            name: name.into(),
            indices: indices.into(),
            value: Some(InitialValue::String(value.into())),
            dimensions: None,
            forbidden: false,
        };
        let mut templates = [CharacterTemplate {
            no: 4,
            csv_no: 12,
            special: false,
            values: vec![
                value("NAME", &[], "Original name"),
                value("CALLNAME", &[], "Original callname"),
                value("CSTR", &[2], "Original CSTR"),
                value("CSTR", &[3], "Untranslated CSTR"),
            ],
        }];
        apply_character_templates(&mut templates, &translations);
        let values = &templates[0].values;
        assert_eq!(values[0].value, Some(InitialValue::String(String::new())));
        assert_eq!(values[1].value, Some(InitialValue::String(String::new())));
        assert_eq!(
            values[2].value,
            Some(InitialValue::String("translated".into()))
        );
        assert_eq!(
            values[3].value,
            Some(InitialValue::String("Untranslated CSTR".into()))
        );
    }

    #[test]
    fn character_rows_commit_only_on_end_and_preserve_default_fields() {
        let (tables, warnings) = load([(
            "CSV/TRCHARA(1).CSV",
            "NO,4\nNAME,Name with space \nCSTR,2,Custom\nENDCHR,\nNO,5\nNAME,uncommitted\n",
        )])
        .unwrap();
        assert!(warnings.is_empty());
        let character = &tables.characters[&4];
        assert_eq!(character.name, "Name with space ");
        assert_eq!(character.callname, "");
        assert_eq!(character.cstr.get(&2).map(String::as_str), Some("Custom"));
        assert!(!tables.characters.contains_key(&5));
    }

    #[test]
    fn duplicate_character_does_not_discard_following_records() {
        let (tables, warnings) = load([
            ("CSV/TRCHARAA.csv", "NO,1\nNAME,first\nENDCHR,\n"),
            (
                "CSV/TRCHARAZ.csv",
                "NO,1\nNAME,duplicate\nENDCHR,\nNO,2\nNAME,second\nENDCHR,\n",
            ),
        ])
        .unwrap();
        assert_eq!(tables.characters[&1].name, "first");
        assert_eq!(tables.characters[&2].name, "second");
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn invalid_cstr_indices_are_ignored_without_integer_wrapping() {
        let (tables, warnings) = load([(
            "CSV/TRCHARA.csv",
            "NO,4\nCSTR,1,original\nCSTR,4294967297,wrapped\nCSTR,not-an-index,invalid\nCSTR,-2,negative\nENDCHR,\n",
        )])
        .unwrap();
        let character = &tables.characters[&4];
        assert_eq!(character.cstr.get(&1).map(String::as_str), Some("original"));
        assert_eq!(
            character.cstr.get(&-2).map(String::as_str),
            Some("negative")
        );
        assert!(!character.cstr.contains_key(&i32::MIN));
        assert_eq!(character.cstr.len(), 2);
        assert_eq!(warnings.len(), 2);
        assert!(
            warnings
                .iter()
                .any(|warning| warning.message.contains("4294967297"))
        );
        assert!(
            warnings
                .iter()
                .any(|warning| warning.message.contains("not-an-index"))
        );
    }
}
