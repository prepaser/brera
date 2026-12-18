#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectIndexTarget {
    pub variable: &'static str,
    pub dimension: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectNameTableSpec {
    pub stem: &'static str,
    pub name_variable: Option<&'static str>,
    pub string_variable: Option<&'static str>,
    pub price_variable: Option<&'static str>,
    pub targets: &'static [ProjectIndexTarget],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectCharacterFieldKind {
    String,
    Integer,
    StringArray,
    Ignored,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectCharacterFieldSpec {
    pub aliases: &'static [&'static str],
    pub kind: ProjectCharacterFieldKind,
    pub variable: Option<&'static str>,
    pub index_table: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectVariableSizeRelationKind {
    Pair,
    Item,
    Palam,
    Cdflag,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectVariableSizeRelationSpec {
    pub kind: ProjectVariableSizeRelationKind,
    pub variables: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectGameBaseFieldKind {
    Integer,
    String,
    WindowTitle,
    RuntimeVersion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectGameBaseFieldSpec {
    pub label: &'static str,
    pub kind: ProjectGameBaseFieldKind,
    pub variables: &'static [&'static str],
    pub default_int: i64,
    pub default_string: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectExtendedDataScope {
    Save,
    Global,
    Static,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectExtendedDataResource {
    Map,
    Xml,
    DataTable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectExtendedDataKeySpec {
    pub name: &'static str,
    pub scope: ProjectExtendedDataScope,
    pub resource: ProjectExtendedDataResource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectDataMatcher {
    Exact(&'static str),
    PrefixSuffix {
        prefix: &'static str,
        suffix: &'static str,
    },
    Extension(&'static str),
    CustomCsv,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectDataFormatSpec {
    pub id: &'static str,
    pub matchers: &'static [ProjectDataMatcher],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectLoadPhase {
    Validate,
    Config,
    Replace,
    Metadata,
    Aliases,
    Indices,
    ExtendedData,
    Characters,
    Renames,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectLoadPhaseSpec {
    pub phase: ProjectLoadPhase,
    pub rank: u8,
    pub requires: &'static [ProjectLoadPhase],
}

include!(concat!(env!("OUT_DIR"), "/project_data.rs"));

pub fn project_name_table(stem: &str) -> Option<&'static ProjectNameTableSpec> {
    PROJECT_NAME_TABLES
        .iter()
        .find(|spec| spec.stem.eq_ignore_ascii_case(stem))
}

pub fn project_name_table_alias(
    alias: &str,
) -> Option<(crate::TranslationTable, &'static ProjectNameTableSpec)> {
    let (table, stem) = match alias {
        "ABL" | "ABLNAME" => (crate::TranslationTable::Abl, "ABL"),
        "BASE" | "BASENAME" => (crate::TranslationTable::Base, "BASE"),
        "CDFLAG1" | "CDFLAGNAME1" => (crate::TranslationTable::Cdflag1, "CDFLAG1"),
        "CDFLAG2" | "CDFLAGNAME2" => (crate::TranslationTable::Cdflag2, "CDFLAG2"),
        "CFLAG" | "CFLAGNAME" => (crate::TranslationTable::Cflag, "CFLAG"),
        "CSTR" | "CSTRNAME" => (crate::TranslationTable::Cstr, "CSTR"),
        "EQUIP" | "EQUIPNAME" => (crate::TranslationTable::Equip, "EQUIP"),
        "EX" | "EXNAME" => (crate::TranslationTable::Ex, "EX"),
        "EXP" | "EXPNAME" => (crate::TranslationTable::Exp, "EXP"),
        "FLAG" | "FLAGNAME" => (crate::TranslationTable::Flag, "FLAG"),
        "GLOBAL" | "GLOBALNAME" => (crate::TranslationTable::Global, "GLOBAL"),
        "GLOBALS" | "GLOBALSNAME" => (crate::TranslationTable::Globals, "GLOBALS"),
        "ITEM" | "ITEMNAME" => (crate::TranslationTable::Item, "ITEM"),
        "MARK" | "MARKNAME" => (crate::TranslationTable::Mark, "MARK"),
        "PALAM" | "PALAMNAME" | "PARAM" | "PARAMNAME" => (crate::TranslationTable::Palam, "PALAM"),
        "SAVESTR" | "SAVESTRNAME" => (crate::TranslationTable::SaveStr, "SAVESTR"),
        "SOURCE" | "SOURCENAME" => (crate::TranslationTable::Source, "SOURCE"),
        "STAIN" | "STAINNAME" => (crate::TranslationTable::Stain, "STAIN"),
        "STR" | "STRNAME" => (crate::TranslationTable::Str, "STRNAME"),
        "TALENT" | "TALENTNAME" => (crate::TranslationTable::Talent, "TALENT"),
        "TCVAR" | "TCVARNAME" => (crate::TranslationTable::Tcvar, "TCVAR"),
        "TEQUIP" | "TEQUIPNAME" => (crate::TranslationTable::Tequip, "TEQUIP"),
        "TFLAG" | "TFLAGNAME" => (crate::TranslationTable::Tflag, "TFLAG"),
        "TRAIN" | "TRAINNAME" => (crate::TranslationTable::Train, "TRAIN"),
        "TSTR" | "TSTRNAME" => (crate::TranslationTable::Tstr, "TSTR"),
        _ => return None,
    };
    Some((table, project_name_table(stem)?))
}

pub fn project_character_field(keyword: &str) -> Option<&'static ProjectCharacterFieldSpec> {
    PROJECT_CHARACTER_FIELDS.iter().find(|spec| {
        spec.aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(keyword))
    })
}

pub fn project_gamebase_field(label: &str) -> Option<&'static ProjectGameBaseFieldSpec> {
    PROJECT_GAMEBASE_FIELDS
        .iter()
        .find(|spec| spec.label == label)
}

pub fn project_extended_data_key(name: &str) -> Option<&'static ProjectExtendedDataKeySpec> {
    PROJECT_EXTENDED_DATA_KEYS
        .iter()
        .find(|spec| spec.name.eq_ignore_ascii_case(name))
}

pub fn project_data_format(path: &str) -> Option<&'static ProjectDataFormatSpec> {
    let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lowercase = filename.to_ascii_lowercase();
    for phase in 0..4 {
        for format in PROJECT_DATA_FORMATS {
            if format
                .matchers
                .iter()
                .any(|matcher| match (phase, matcher) {
                    (0, ProjectDataMatcher::Exact(value)) => filename.eq_ignore_ascii_case(value),
                    (1, ProjectDataMatcher::PrefixSuffix { prefix, suffix }) => {
                        lowercase.starts_with(prefix) && lowercase.ends_with(suffix)
                    }
                    (2, ProjectDataMatcher::Extension(value)) => lowercase
                        .rsplit_once('.')
                        .is_some_and(|(_, extension)| extension == *value),
                    (3, ProjectDataMatcher::CustomCsv) => lowercase.ends_with(".csv"),
                    _ => false,
                })
            {
                return Some(format);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        PROJECT_CHARACTER_FIELDS, PROJECT_DATA_FORMATS, PROJECT_EXTENDED_DATA_KEYS,
        PROJECT_GAMEBASE_FIELDS, PROJECT_LOAD_PHASES, PROJECT_NAME_TABLES,
        PROJECT_VARIABLE_SIZE_RELATIONS, ProjectVariableSizeRelationKind, project_character_field,
        project_data_format, project_extended_data_key, project_gamebase_field, project_name_table,
        project_name_table_alias,
    };
    use std::collections::HashSet;

    #[test]
    fn name_table_registry_is_unique_and_addressable() {
        assert_eq!(PROJECT_NAME_TABLES.len(), 29);
        let mut stems = HashSet::new();
        for spec in PROJECT_NAME_TABLES {
            assert!(stems.insert(spec.stem), "{}", spec.stem);
            assert_eq!(
                project_name_table(&spec.stem.to_ascii_lowercase()),
                Some(spec)
            );
        }
    }

    #[test]
    fn translation_name_aliases_share_the_generated_name_tables() {
        let (table, spec) = project_name_table_alias("TALENTNAME").unwrap();
        assert_eq!(table, crate::TranslationTable::Talent);
        assert_eq!(spec.stem, "TALENT");
        let (table, spec) = project_name_table_alias("STR").unwrap();
        assert_eq!(table, crate::TranslationTable::Str);
        assert_eq!(spec.stem, "STRNAME");
        assert!(project_name_table_alias("talentname").is_none());
        assert!(project_name_table_alias("DAYNAME").is_none());
    }

    #[test]
    fn character_field_registry_is_unique_and_addressable() {
        assert_eq!(PROJECT_CHARACTER_FIELDS.len(), 15);
        let mut aliases = HashSet::new();
        for spec in PROJECT_CHARACTER_FIELDS {
            for alias in spec.aliases {
                assert!(aliases.insert(alias.to_uppercase()), "{alias}");
                assert_eq!(project_character_field(alias), Some(spec));
            }
        }
    }

    #[test]
    fn variable_size_registry_covers_emuee_relations() {
        assert_eq!(PROJECT_VARIABLE_SIZE_RELATIONS.len(), 26);
        assert_eq!(
            PROJECT_VARIABLE_SIZE_RELATIONS
                .iter()
                .filter(|relation| relation.kind == ProjectVariableSizeRelationKind::Pair)
                .count(),
            23
        );
        assert!(PROJECT_VARIABLE_SIZE_RELATIONS.iter().any(|relation| {
            relation.kind == ProjectVariableSizeRelationKind::Item
                && relation.variables == ["ITEMNAME", "ITEMPRICE"]
        }));
        assert!(
            !PROJECT_VARIABLE_SIZE_RELATIONS
                .iter()
                .any(|relation| relation.variables.contains(&"TRAIN"))
        );
    }

    #[test]
    fn gamebase_registry_is_complete_and_addressable() {
        assert_eq!(PROJECT_GAMEBASE_FIELDS.len(), 13);
        for spec in PROJECT_GAMEBASE_FIELDS {
            assert_eq!(project_gamebase_field(spec.label), Some(spec));
        }
        assert!(project_gamebase_field("最小適用可能バージョン").is_none());
    }

    #[test]
    fn extended_data_registry_is_complete_and_addressable() {
        assert_eq!(PROJECT_EXTENDED_DATA_KEYS.len(), 9);
        let mut names = HashSet::new();
        for spec in PROJECT_EXTENDED_DATA_KEYS {
            assert!(names.insert(spec.name), "{}", spec.name);
            assert_eq!(
                project_extended_data_key(&spec.name.to_ascii_lowercase()),
                Some(spec)
            );
        }
    }

    #[test]
    fn project_data_formats_classify_specific_files_before_custom_csv() {
        assert_eq!(PROJECT_DATA_FORMATS.len(), 12);
        for (path, expected) in [
            ("CSV/GAMEBASE.CSV", "gamebase"),
            ("CSV/VariableSize.csv", "variable-size"),
            ("CSV/EXPLV.csv", "exp-level"),
            ("CSV/abl.csv", "name-table"),
            ("CSV/Chara12_patch.csv", "character-template"),
            ("CSV/TRChara12.csv", "anchor-translation"),
            ("CSV/ABL_TR.csv", "anchor-translation"),
            ("CSV/CUSTOM_TR.csv", "erd-index"),
            ("CSV/VarExtAddon.csv", "extended-data"),
            ("CSV/_Rename.csv", "rename"),
            ("CSV/_Replace.csv", "replace"),
            ("CSV/ABL.als", "alias-table"),
            ("CSV/CUSTOM.erd", "erd-index"),
            ("CSV/CUSTOM.csv", "erd-index"),
            ("debug/_DEFAULT.CONFIG", "runtime-config"),
        ] {
            assert_eq!(
                project_data_format(path).map(|format| format.id),
                Some(expected)
            );
        }
        assert!(project_data_format("CSV/readme.txt").is_none());
    }

    #[test]
    fn project_load_phases_are_topologically_ordered() {
        assert_eq!(PROJECT_LOAD_PHASES.len(), 9);
        for (rank, spec) in PROJECT_LOAD_PHASES.iter().enumerate() {
            assert_eq!(usize::from(spec.rank), rank);
            for dependency in spec.requires {
                let dependency_rank = PROJECT_LOAD_PHASES
                    .iter()
                    .position(|candidate| candidate.phase == *dependency)
                    .expect("registered load-phase dependency");
                assert!(dependency_rank < rank);
            }
        }
    }
}
