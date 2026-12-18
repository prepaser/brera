use brera_codec::quick;
use brera_core::{ProgramBundle, ProgramSource, compile_bundle};
use brera_vm::{SnapshotError, Vm};

fn program() -> brera_core::Program {
    compile_bundle(ProgramBundle {
        sources: vec![ProgramSource {
            path: "ERB/TEST.ERB".into(),
            text: "@SYSTEM_TITLE\nRETURN\n".into(),
            layer: 0,
        }],
        ..ProgramBundle::default()
    })
    .expect("compile test program")
}

#[test]
fn quick_round_trip_omits_static_strings_and_restores_dynamic_suffix() {
    let program = program();
    let mut snapshot = Vm::new(program.clone()).snapshot_compact();
    snapshot.runtime_strings.push("dynamic".into());
    let encoded = quick::encode(&snapshot).expect("encode quick");

    assert!(encoded.starts_with(b"BRERAQ1\0"));
    let decoded = quick::decode(&encoded).expect("decode quick");
    assert_eq!(decoded, snapshot);
    Vm::restore(program, decoded).expect("restore quick");
}

#[test]
fn quick_rejects_corrupt_base_count_and_digest_on_restore() {
    let program = program();
    let snapshot = Vm::new(program.clone()).snapshot_compact();

    let mut bad_count = snapshot.clone();
    bad_count.runtime_string_base.as_mut().unwrap().len += 1;
    let bad_count = quick::encode(&bad_count).expect("encode count corruption");
    assert!(matches!(
        Vm::restore(program.clone(), quick::decode(&bad_count).unwrap()),
        Err(SnapshotError::Malformed("runtime string table"))
    ));

    let mut bad_digest = snapshot;
    bad_digest.runtime_string_base.as_mut().unwrap().digest[0] ^= 1;
    let bad_digest = quick::encode(&bad_digest).expect("encode digest corruption");
    assert!(matches!(
        Vm::restore(program, quick::decode(&bad_digest).unwrap()),
        Err(SnapshotError::Malformed("runtime string table"))
    ));
}

#[test]
fn quick_rejects_duplicate_dynamic_strings_and_invalid_snapshot_version() {
    let program = program();
    let mut duplicate = Vm::new(program.clone()).snapshot_compact();
    duplicate
        .runtime_strings
        .extend(["dynamic".into(), "dynamic".into()]);
    let duplicate = quick::encode(&duplicate).expect("encode duplicate strings");
    assert!(matches!(
        Vm::restore(program.clone(), quick::decode(&duplicate).unwrap()),
        Err(SnapshotError::Malformed("runtime string table"))
    ));

    let mut invalid_version = Vm::new(program.clone()).snapshot_compact();
    invalid_version.version = 5;
    let invalid_version = quick::encode(&invalid_version).expect("encode version corruption");
    assert!(matches!(
        Vm::restore(program, quick::decode(&invalid_version).unwrap()),
        Err(SnapshotError::Version(5))
    ));
}

#[test]
fn quick_rejects_bad_magic_and_oversized_input() {
    let program = program();
    let snapshot = Vm::new(program).snapshot_compact();
    let mut bad_magic = quick::encode(&snapshot).expect("encode quick");
    bad_magic[0] ^= 1;
    assert!(matches!(
        quick::decode(&bad_magic),
        Err(brera_codec::CodecError::Unsupported(_))
    ));

    for version in [b'2', b'3'] {
        let mut old = quick::encode(&snapshot).unwrap();
        old[6] = version;
        assert!(matches!(
            quick::decode(&old),
            Err(brera_codec::CodecError::Unsupported(_))
        ));
    }

    let oversized = vec![0; quick::MAX_QUICK_SAVE_BYTES + 1];
    assert!(matches!(
        quick::decode(&oversized),
        Err(brera_codec::CodecError::Invalid(_))
    ));
}

#[test]
fn compact_restore_rejects_static_duplicates_without_mutating_the_vm() {
    let mut program = program();
    program.strings.push("static-only".into());
    let runtime = Vm::new(program);
    let before = quick::encode_vm(&runtime).unwrap();
    let mut snapshot = runtime.snapshot_compact();
    snapshot.runtime_strings.push("static-only".into());
    assert!(matches!(
        runtime.prepare_snapshot(snapshot),
        Err(SnapshotError::Malformed("runtime string table"))
    ));
    assert_eq!(quick::encode_vm(&runtime).unwrap(), before);
}
