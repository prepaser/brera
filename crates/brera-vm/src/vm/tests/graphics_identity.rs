use super::*;

#[test]
fn sprite_capture_survives_nested_queries_and_both_snapshot_representations() {
    for streamed in [false, true] {
        let mut runtime = vm("#DIM MATRIX, 5, 5\n@SYSTEM_TITLE\n\
             PRINTVL CBGSETSPRITE(\"S\", LATE(), 0, 1)\n\
             CBGSETSPRITE \"S\", LATE(), 0, 1\n\
             PRINTVL GDRAWSPRITE(7, \"S\", LATE(), 0, 1, 1, MATRIX)\n\
             GDRAWSPRITE 7, \"S\", LATE(), 0, 1, 1, MATRIX\n\
             PRINTVL CBGSETBUTTONSPRITE(1, \"MISSING\", \"S\", LATE(), 0, 1)\n\
             CBGSETBUTTONSPRITE 1, \"MISSING\", \"S\", LATE(), 0, 1\n\
             RETURN\n@LATE\n#FUNCTION\nRETURNF SPRITECREATED(\"OTHER\") - 1\n");
        let mut captured_calls = 0;
        let mut snapshots = 0;
        let mut halted = false;
        for _ in 0..200 {
            match runtime.run(1_000) {
                VmEvent::HostRequest { id, request } => match request {
                    HostRequest::SpriteCreated {
                        name,
                        retained_sprites,
                        ..
                    } => {
                        let capture = matches!(
                            runtime.host_wait.as_ref().unwrap().continuation,
                            crate::vm::HostContinuation::ExpressionSpriteCreatedCapture
                        );
                        assert_eq!(capture, name != "OTHER");
                        assert_eq!(retained_sprites, (!capture).then_some(vec![41]));
                        let generation = match name.as_str() {
                            "S" => 41,
                            "MISSING" => 0,
                            _ => 77,
                        };
                        runtime
                            .resume_host(
                                id,
                                HostResponse::SpriteCreated {
                                    value: i64::from(generation != 0),
                                    generation,
                                },
                            )
                            .unwrap();
                        assert_eq!(
                            runtime.pending_sprite_generation,
                            capture.then_some(generation)
                        );
                        let owned = runtime.snapshot_compact();
                        let view = serde_json::to_value(runtime.snapshot_view()).unwrap();
                        assert_eq!(view, serde_json::to_value(&owned).unwrap());
                        let snapshot = if streamed {
                            serde_json::from_value(view).unwrap()
                        } else {
                            owned
                        };
                        runtime = Vm::restore(runtime.program.clone(), snapshot).unwrap();
                        snapshots += 1;
                    }
                    HostRequest::Graphics {
                        command: GraphicsCommand::Created,
                        sprite_identity,
                        ..
                    } => {
                        assert_eq!(sprite_identity, None);
                        runtime
                            .resume_host(id, HostResponse::Integer { value: 1 })
                            .unwrap();
                    }
                    HostRequest::Graphics {
                        command,
                        sprite_identity,
                        selected_sprite_identity,
                        retained_sprites,
                        ..
                    } if matches!(
                        command,
                        GraphicsCommand::DrawSprite
                            | GraphicsCommand::CbgSetSprite
                            | GraphicsCommand::CbgSetButtonSprite
                    ) =>
                    {
                        if command == GraphicsCommand::CbgSetButtonSprite {
                            assert_eq!(sprite_identity, Some(0));
                            assert_eq!(selected_sprite_identity, Some(41));
                        } else {
                            assert_eq!(sprite_identity, Some(41));
                            assert_eq!(selected_sprite_identity, None);
                        }
                        assert_eq!(retained_sprites, Some(vec![41]));
                        captured_calls += 1;
                        runtime
                            .resume_host(id, HostResponse::Integer { value: 1 })
                            .unwrap();
                    }
                    request => panic!("unexpected request: {request:?}"),
                },
                VmEvent::Yield | VmEvent::OutputBatch { .. } => {}
                VmEvent::Halt { .. } => {
                    halted = true;
                    break;
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
        assert!(halted);
        assert_eq!(captured_calls, 6);
        assert_eq!(snapshots, 14);
    }
}
