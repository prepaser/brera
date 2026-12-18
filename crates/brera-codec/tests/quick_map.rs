use brera_codec::quick;
use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};
use brera_vm::{HostResponse, Vm, VmEvent};
use std::sync::Arc;

#[test]
fn map_set_target_identity_survives_quick_snapshot_codec() {
    let program = Arc::new(
        compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            gamebase_version_defined: false,
            sources: vec![ProgramSource {
                path: "ERB/TITLE.ERB".into(),
                text: "@START\nRETURN\n@SYSTEM_TITLE\nRESULT = MAP_CREATE(\"m\")\nPRINTVL MAP_SET(\"m\", GETLINESTR(\"-=\"), \"value\")\nRETURN\n"
                    .into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile map snapshot fixture"),
    );
    let mut original = Vm::new_without_load_label(program.clone());
    let event = loop {
        match original.run(100) {
            event @ VmEvent::HostRequest { .. } => break event,
            VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
            event => panic!("expected MAP_SET key evaluation to suspend, got {event:?}"),
        }
    };
    let VmEvent::HostRequest { id, .. } = event else {
        panic!("expected MAP_SET key evaluation to suspend");
    };
    let snapshot = original.snapshot();
    let wire = quick::encode(&snapshot).expect("encode map snapshot");
    let decoded = quick::decode(&wire).expect("decode map snapshot");
    assert_eq!(
        decoded.string_map_generations,
        snapshot.string_map_generations
    );
    assert_eq!(
        decoded.string_map_next_generation,
        snapshot.string_map_next_generation
    );

    let mut restored = Vm::restore(program, decoded).expect("restore map snapshot");
    assert_eq!(restored.run(100), event);
    restored
        .resume_host(id, HostResponse::Text { value: "1".into() })
        .expect("resume map key evaluation");
    for _ in 0..100 {
        if matches!(restored.run(100), VmEvent::Halt { .. }) {
            break;
        }
    }
    let map_name = brera_core::EraString::from("m");
    let key = brera_core::EraString::from("1");
    assert_eq!(
        restored.snapshot().string_maps[&map_name][&key],
        brera_core::EraString::from("value")
    );
}
