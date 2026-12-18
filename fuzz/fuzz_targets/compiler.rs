#![no_main]

use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(64 * 1024)];
    let split = data.len() / 2;
    let _ = compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: vec![
            ProgramSource {
                path: "FUZZ.ERH".into(),
                text: String::from_utf8_lossy(&data[..split]).into_owned(),
                layer: 0,
            },
            ProgramSource {
                path: "FUZZ.ERB".into(),
                text: String::from_utf8_lossy(&data[split..]).into_owned(),
                layer: 1,
            },
        ],
        ..ProgramBundle::default()
    });
});
