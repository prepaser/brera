use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompilePhase {
    Discovery,
    Headers,
    Bodies,
    Link,
    Verify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileProgress {
    pub phase: CompilePhase,
    pub completed: u32,
    pub total: u32,
    pub retained_source_bytes: u64,
    pub instruction_count: u32,
}
