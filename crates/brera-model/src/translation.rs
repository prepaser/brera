use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationTables {
    #[serde(default)]
    pub param_names: bool,
    #[serde(default)]
    pub tables: BTreeMap<String, Vec<(String, String)>>,
    #[serde(default)]
    pub characters: BTreeMap<i64, CharacterTranslation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_contexts: Vec<SourceTranslationContext>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceTranslationContext {
    pub source: u32,
    pub line: u32,
    pub context: u8,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum TranslationTable {
    Abl,
    Talent,
    Exp,
    Mark,
    Palam,
    Param,
    Item,
    Train,
    Base,
    Source,
    Ex,
    Equip,
    Tequip,
    Flag,
    Tflag,
    Cflag,
    Tcvar,
    Cstr,
    Stain,
    Cdflag1,
    Cdflag2,
    Str,
    Tstr,
    SaveStr,
    Global,
    Globals,
    #[default]
    All,
}

impl TranslationTable {
    pub fn from_source_line(line: &str) -> Self {
        if !line.contains("NAME") {
            return Self::All;
        }
        const SEPARATORS: &str = "+-*/%=!<>|&^~\"(){}[],.:\\@$#?;'";
        let markers = [
            ("ABLNAME", Self::Abl),
            ("TALENTNAME", Self::Talent),
            ("EXPNAME", Self::Exp),
            ("MARKNAME", Self::Mark),
            ("PALAMNAME", Self::Palam),
            ("PARAMNAME", Self::Param),
            ("ITEMNAME", Self::Item),
            ("TRAINNAME", Self::Train),
            ("BASENAME", Self::Base),
            ("SOURCENAME", Self::Source),
            ("EXNAME", Self::Ex),
            ("EQUIPNAME", Self::Equip),
            ("TEQUIPNAME", Self::Tequip),
            ("FLAGNAME", Self::Flag),
            ("TFLAGNAME", Self::Tflag),
            ("CFLAGNAME", Self::Cflag),
            ("TCVARNAME", Self::Tcvar),
            ("CSTRNAME", Self::Cstr),
            ("STAINNAME", Self::Stain),
            ("CDFLAGNAME1", Self::Cdflag1),
            ("CDFLAGNAME2", Self::Cdflag2),
            ("STRNAME", Self::Str),
            ("TSTRNAME", Self::Tstr),
            ("SAVESTRNAME", Self::SaveStr),
            ("GLOBALNAME", Self::Global),
            ("GLOBALSNAME", Self::Globals),
        ];
        line.split(|ch: char| ch.is_control() || ch.is_whitespace() || SEPARATORS.contains(ch))
            .filter_map(|word| markers.iter().position(|(marker, _)| *marker == word))
            .min()
            .map_or(Self::All, |index| markers[index].1)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Abl => "Abl",
            Self::Talent => "Talent",
            Self::Exp => "Exp",
            Self::Mark => "Mark",
            Self::Palam => "Palam",
            Self::Param => "Param",
            Self::Item => "Item",
            Self::Train => "Train",
            Self::Base => "Base",
            Self::Source => "Source",
            Self::Ex => "Ex",
            Self::Equip => "EQUIP",
            Self::Tequip => "TEQUIP",
            Self::Flag => "Flag",
            Self::Tflag => "TFLAG",
            Self::Cflag => "Cflag",
            Self::Tcvar => "Tcvar",
            Self::Cstr => "CSTR",
            Self::Stain => "Stain",
            Self::Cdflag1 => "Cdflag1",
            Self::Cdflag2 => "Cdflag2",
            Self::Str => "Str",
            Self::Tstr => "TSTR",
            Self::SaveStr => "SaveStr",
            Self::Global => "GLOBAL",
            Self::Globals => "GLOBALS",
            Self::All => "ALL",
        }
    }

    pub const fn id(self) -> u8 {
        self as u8
    }

    pub const fn from_id(id: u8) -> Self {
        match id {
            0 => Self::Abl,
            1 => Self::Talent,
            2 => Self::Exp,
            3 => Self::Mark,
            4 => Self::Palam,
            5 => Self::Param,
            6 => Self::Item,
            7 => Self::Train,
            8 => Self::Base,
            9 => Self::Source,
            10 => Self::Ex,
            11 => Self::Equip,
            12 => Self::Tequip,
            13 => Self::Flag,
            14 => Self::Tflag,
            15 => Self::Cflag,
            16 => Self::Tcvar,
            17 => Self::Cstr,
            18 => Self::Stain,
            19 => Self::Cdflag1,
            20 => Self::Cdflag2,
            21 => Self::Str,
            22 => Self::Tstr,
            23 => Self::SaveStr,
            24 => Self::Global,
            25 => Self::Globals,
            _ => Self::All,
        }
    }

    pub fn context_from_source_line(line: &str) -> u8 {
        let table = Self::from_source_line(line);
        let return_fallback = line.contains("RETURNF");
        let html_translation = line.contains("<nonbutton");
        if table == Self::All && !return_fallback && !html_translation {
            0
        } else {
            ((table.id() + 1) << 2) | u8::from(return_fallback) | (u8::from(html_translation) << 1)
        }
    }

    pub const fn from_context(context: u8) -> Self {
        let id = context >> 2;
        if id == 0 {
            Self::All
        } else {
            Self::from_id(id - 1)
        }
    }

    pub const fn context_suppresses_fallback(context: u8) -> bool {
        context & 1 != 0
    }

    pub const fn context_enables_html(context: u8) -> bool {
        context & 2 != 0
    }
}

impl TranslationTables {
    pub(crate) fn has_valid_source_contexts(&self, source_count: usize) -> bool {
        let mut previous = None;
        self.source_contexts.iter().all(|context| {
            let key = (context.source, context.line);
            let table = context.context >> 2;
            let valid = (context.source as usize) < source_count
                && context.line > 0
                && context.context != 0
                && (1..=27).contains(&table)
                && previous.is_none_or(|previous| previous < key);
            previous = Some(key);
            valid
        })
    }

    pub fn source_context(&self, source: u32, line: u32) -> u8 {
        self.source_contexts
            .binary_search_by_key(&(source, line), |context| (context.source, context.line))
            .ok()
            .map_or(0, |index| self.source_contexts[index].context)
    }

    pub fn lookup_exact(&self, table: &str, key: &str) -> Option<&str> {
        let table = if self.param_names && table == "Palam" {
            "Param"
        } else {
            table
        };
        self.tables
            .get(table)?
            .iter()
            .find_map(|(original, translated)| {
                (original.as_str() == key).then_some(translated.as_str())
            })
    }

    pub fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.characters.is_empty()
    }

    pub fn is_enabled(&self) -> bool {
        !self.is_empty()
    }

    pub fn has_name_tables(&self) -> bool {
        !self.tables.is_empty()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterTranslation {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub callname: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub mastername: String,
    #[serde(default)]
    pub cstr: BTreeMap<i32, String>,
}

#[cfg(test)]
mod tests {
    use super::{CharacterTranslation, TranslationTable, TranslationTables};

    #[test]
    fn lookup_is_exact_and_preserves_param_name_alias() {
        let mut tables = TranslationTables::default();
        tables
            .tables
            .insert("Param".into(), vec![("exact".into(), "translated".into())]);
        assert_eq!(tables.lookup_exact("Param", "exact"), Some("translated"));
        assert_eq!(tables.lookup_exact("Param", "Exact"), None);
        assert_eq!(tables.lookup_exact("param", "exact"), None);
        tables.param_names = true;
        assert_eq!(tables.lookup_exact("Palam", "exact"), Some("translated"));
    }

    #[test]
    fn character_fields_default_to_the_anchor_template_values() {
        assert_eq!(CharacterTranslation::default().name, "");
        assert!(CharacterTranslation::default().cstr.is_empty());
    }

    #[test]
    fn source_line_table_uses_the_anchor_order_and_markers() {
        assert_eq!(
            TranslationTable::from_source_line("PRINTFORM %TALENTNAME:X%"),
            TranslationTable::Talent
        );
        assert_eq!(
            TranslationTable::from_source_line("PRINTFORMS %PARAMNAME:X%"),
            TranslationTable::Param
        );
        assert_eq!(
            TranslationTable::from_source_line("printform %talentname:x%"),
            TranslationTable::All
        );
        assert_eq!(TranslationTable::All.name(), "ALL");
    }

    #[test]
    fn source_line_table_matches_complete_name_markers() {
        for (name, expected) in [
            ("EQUIPNAME", TranslationTable::Equip),
            ("TEQUIPNAME", TranslationTable::Tequip),
            ("FLAGNAME", TranslationTable::Flag),
            ("TFLAGNAME", TranslationTable::Tflag),
            ("CFLAGNAME", TranslationTable::Cflag),
            ("CDFLAGNAME1", TranslationTable::Cdflag1),
            ("CDFLAGNAME2", TranslationTable::Cdflag2),
            ("STRNAME", TranslationTable::Str),
            ("TSTRNAME", TranslationTable::Tstr),
            ("SAVESTRNAME", TranslationTable::SaveStr),
        ] {
            let line = format!("PRINTFORML %\"Foo\"% %{name}:0%");
            assert_eq!(
                TranslationTable::from_source_line(&line),
                expected,
                "{name}"
            );
        }
        for name in ["XFLAGNAME", "FLAGNAME_2", "FLAGNAME한", "CDFLAG1NAME"] {
            assert_eq!(
                TranslationTable::from_source_line(name),
                TranslationTable::All,
                "{name}"
            );
        }
        assert_eq!(
            TranslationTable::from_source_line("PRINTFORML %TEQUIPNAME:0% %EQUIPNAME:0%"),
            TranslationTable::Equip
        );
    }

    #[test]
    fn source_context_metadata_is_sorted_and_references_valid_lines() {
        let mut tables = TranslationTables {
            source_contexts: vec![
                super::SourceTranslationContext {
                    source: 0,
                    line: 1,
                    context: TranslationTable::context_from_source_line("ABLNAME"),
                },
                super::SourceTranslationContext {
                    source: 1,
                    line: 2,
                    context: TranslationTable::context_from_source_line("ITEMNAME"),
                },
            ],
            ..TranslationTables::default()
        };
        assert!(tables.has_valid_source_contexts(2));
        assert!(!tables.has_valid_source_contexts(1));
        tables.source_contexts.swap(0, 1);
        assert!(!tables.has_valid_source_contexts(2));
    }
}
