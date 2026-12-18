use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum ProjectConfigValue {
    Int(i64),
    String(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectConfigKind {
    Boolean,
    Integer,
    Color,
    String,
    Enum,
    StringList,
    IntegerList,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectConfigDefault {
    Int(i64),
    String(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectConfigSpec {
    pub code: &'static str,
    pub japanese: &'static str,
    pub english: &'static str,
    pub kind: ProjectConfigKind,
    pub default: ProjectConfigDefault,
    pub source: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectConfigLayerParser {
    Config,
    Debug,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectConfigLayerSpec {
    pub filename: &'static str,
    pub path: &'static str,
    pub fallback_filename: Option<&'static str>,
    pub fallback_path: Option<&'static str>,
    pub rank: u8,
    pub parser: ProjectConfigLayerParser,
}

include!(concat!(env!("OUT_DIR"), "/runtime_config.rs"));

impl crate::ProjectConfig {
    pub fn runtime_flag(&self, key: &str) -> bool {
        let Some(spec) = project_config_spec(key) else {
            return false;
        };
        match self.runtime_values.get(spec.code) {
            Some(ProjectConfigValue::Int(value)) => *value != 0,
            _ => matches!(spec.default, ProjectConfigDefault::Int(value) if value != 0),
        }
    }
}

pub fn project_config_spec(key: &str) -> Option<&'static ProjectConfigSpec> {
    PROJECT_CONFIG.iter().find(|spec| {
        spec.code.eq_ignore_ascii_case(key)
            || spec.japanese.eq_ignore_ascii_case(key)
            || spec.english.eq_ignore_ascii_case(key)
    })
}

pub fn project_config_layer(path: &str) -> Option<&'static ProjectConfigLayerSpec> {
    let path = path.replace('\\', "/");
    PROJECT_CONFIG_LAYERS.iter().find(|spec| {
        spec.path.eq_ignore_ascii_case(&path)
            || spec
                .fallback_path
                .is_some_and(|fallback| fallback.eq_ignore_ascii_case(&path))
    })
}

#[cfg(test)]
mod tests {
    use super::{PROJECT_CONFIG, PROJECT_CONFIG_LAYERS, project_config_layer, project_config_spec};
    use std::collections::HashSet;

    #[test]
    fn registry_is_complete_unique_and_alias_addressable() {
        assert_eq!(PROJECT_CONFIG.len(), 125);
        let mut codes = HashSet::new();
        for spec in PROJECT_CONFIG {
            assert!(
                codes.insert(spec.code.to_ascii_uppercase()),
                "{}",
                spec.code
            );
            assert_eq!(project_config_spec(spec.code), Some(spec));
            assert_eq!(project_config_spec(spec.japanese), Some(spec));
            assert_eq!(
                project_config_spec(&spec.english.to_ascii_lowercase()),
                Some(spec)
            );
        }
    }

    #[test]
    fn layer_registry_is_ordered_and_addressable() {
        assert_eq!(PROJECT_CONFIG_LAYERS.len(), 4);
        for (rank, layer) in PROJECT_CONFIG_LAYERS.iter().enumerate() {
            assert_eq!(usize::from(layer.rank), rank);
            assert_eq!(
                project_config_layer(&layer.path.to_ascii_uppercase()),
                Some(layer)
            );
            if let Some(path) = layer.fallback_path {
                assert_eq!(project_config_layer(path), Some(layer));
            }
        }
        assert!(project_config_layer("other.config").is_none());
        assert!(project_config_layer("extra/_DEFAULT.CONFIG").is_none());
    }
}
