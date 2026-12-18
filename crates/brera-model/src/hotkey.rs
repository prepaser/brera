use serde::{Deserialize, Serialize};

use crate::Span;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyProgram {
    pub code: Vec<HotkeyInstruction>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HotkeyInstruction {
    JumpIfFalse {
        target: u32,
        expression: HotkeyExpression,
        span: Span,
    },
    Return {
        expression: HotkeyExpression,
        span: Span,
    },
}

impl HotkeyInstruction {
    pub(crate) fn span(&self) -> Span {
        match self {
            Self::JumpIfFalse { span, .. } | Self::Return { span, .. } => *span,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HotkeyExpression {
    Number { value: i32 },
    KeyEquals { value: i32 },
    StateEquals { index: u32, value: i64 },
    StateGet { index: u32 },
}
