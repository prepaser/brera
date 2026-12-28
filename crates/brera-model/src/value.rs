use serde::{Deserialize, Serialize};

use crate::EraString;

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Value {
    #[default]
    Empty,
    Int(i64),
    #[serde(rename = "string")]
    Text(EraString),
}

impl Value {
    pub fn as_int(&self) -> i64 {
        match self {
            Self::Int(value) => *value,
            Self::Text(value) => value.to_string_lossy().trim().parse().unwrap_or(0),
            Self::Empty => 0,
        }
    }

    pub fn as_string(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Text(value) => value.to_string_lossy(),
            Self::Empty => String::new(),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Self::Int(value) => *value != 0,
            Self::Text(value) => !value.is_empty(),
            Self::Empty => false,
        }
    }
}

impl Value {
    pub fn string(value: impl Into<EraString>) -> Self {
        Self::Text(value.into())
    }

    #[allow(non_snake_case)]
    pub fn String(value: impl Into<EraString>) -> Self {
        Self::string(value)
    }

    pub fn as_era_string(&self) -> EraString {
        match self {
            Self::Int(value) => value.to_string().into(),
            Self::Text(value) => value.clone(),
            Self::Empty => EraString::new(),
        }
    }

    pub fn into_era_string(self) -> EraString {
        match self {
            Self::Int(value) => value.to_string().into(),
            Self::Text(value) => value,
            Self::Empty => EraString::new(),
        }
    }
}
