#![no_main]

use brera_codec::project::{ProjectFile, prepare};
use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};
use libfuzzer_sys::fuzz_target;

const PATHS: [&str; 10] = [
    "CSV/GameBase.csv",
    "CSV/VariableSize.csv",
    "CSV/_Config.csv",
    "CSV/_DebugConfig.csv",
    "CSV/_Replace.csv",
    "CSV/Abl.csv",
    "CSV/_Rename.csv",
    "CSV/FLAG@1.ERD",
    "CSV/Chara0.csv",
    "CSV/VariableExtended.csv",
];

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(64 * 1024)];
    let width = data.len().div_ceil(PATHS.len()).max(1);
    let files = PATHS
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let start = (index * width).min(data.len());
            let end = (start + width).min(data.len());
            ProjectFile {
                layer: 0,
                path: (*path).into(),
                text: String::from_utf8_lossy(&data[start..end]).into_owned(),
            }
        })
        .collect();
    let bundle = ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![ProgramSource {
            path: "FUZZ.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN 0".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    };
    if let Ok(bundle) = prepare(bundle, files) {
        let _ = compile_bundle(bundle);
    }
});
