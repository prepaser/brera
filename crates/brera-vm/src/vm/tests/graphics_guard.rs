use super::*;

#[test]
fn graphics_guards_precede_later_argument_side_effects() {
    let cases = [
        (
            "GSETCOLOR(7, TOUCH(), TOUCH(), TOUCH())",
            &[][..],
            false,
            "0\n0",
        ),
        (
            "GCREATE(7, 1 + TOUCH(), 1 + TOUCH())",
            &[7][..],
            false,
            "0\n0",
        ),
        (
            "GDRAWG(7, 8 + TOUCH(), TOUCH(), 0, 1, 1, 0, 0, 1, 1)",
            &[][..],
            false,
            "0\n0",
        ),
        (
            "GDRAWG(7, 8 + TOUCH(), TOUCH(), 0, 1, 1, 0, 0, 1, 1)",
            &[7][..],
            false,
            "0\n1",
        ),
        (
            "GDRAWG(7, 8, 0, 0, 1, 1, 0, 0, 1, 1, CM:TOUCH():0)",
            &[7][..],
            false,
            "0\n0",
        ),
        ("SPRITECREATE(\"S\", TOUCH())", &[][..], true, "0\n0"),
        (
            "SPRITEGETCOLOR(\"S\", TOUCH(), TOUCH())",
            &[][..],
            false,
            "-1\n0",
        ),
        (
            "GSETCOLOR(7, TOUCH(), TOUCH(), TOUCH())",
            &[7][..],
            false,
            "1\n3",
        ),
    ];
    for (expression, graphics, sprite, expected) in cases {
        for restore in [false, true] {
            let source = format!(
                "#DIM SIDE\n#DIM CM, 5, 5\n@SYSTEM_TITLE\nPRINTVL {expression}\nPRINTVL SIDE\nRETURN\n@TOUCH\n#FUNCTION\nSIDE += 1\nRETURNF 0\n"
            );
            let mut runtime = vm(&source);
            let mut output = Vec::new();
            let mut halted = false;
            for _ in 0..1_000 {
                match runtime.run(if restore { 1 } else { 1_000 }) {
                    VmEvent::Yield => {}
                    VmEvent::OutputBatch { ops } => output.extend(ops),
                    VmEvent::HostRequest { id, request } => {
                        let value = match request {
                            HostRequest::Graphics {
                                command: GraphicsCommand::Created,
                                arguments,
                                ..
                            } => i64::from(graphics.contains(&arguments[0].as_int())),
                            HostRequest::SpriteCreated { .. } => i64::from(sprite),
                            HostRequest::Graphics { .. } => 1,
                            event => panic!("unexpected request: {event:?}"),
                        };
                        runtime
                            .resume_host(id, HostResponse::Integer { value })
                            .unwrap();
                        continue;
                    }
                    VmEvent::Halt { .. } => {
                        halted = true;
                        break;
                    }
                    event => panic!("{expression}: {event:?}"),
                }
                if restore {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                }
            }
            assert!(halted, "{expression}");
            assert_eq!(
                output_text(&output),
                expected,
                "{expression}, restore={restore}"
            );
        }
    }
}

#[test]
fn statement_graphics_guards_stop_second_receivers_and_later_arguments() {
    let cases = [
        ("GCREATE 7, 1 + TOUCH(), 1 + TOUCH()", "create"),
        ("GDRAWG 7, 8, TOUCH(), 0, 1, 1, 0, 0, 1, 1", "drawg"),
        ("GDRAWSPRITE 7, \"S\", TOUCH(), 0", "drawsprite"),
    ];
    for (statement, mode) in cases {
        for restore in [false, true] {
            let source = format!(
                "#DIM SIDE\n@SYSTEM_TITLE\n{statement}\nPRINTVL SIDE\nPRINTVL RESULT\nRETURN\n@TOUCH\n#FUNCTION\nSIDE += 1\nRETURNF 0\n"
            );
            let mut runtime = vm(&source);
            let mut output = Vec::new();
            let mut halted = false;
            let mut saw_drawg_source = false;
            for _ in 0..200 {
                match runtime.run(if restore { 1 } else { 1_000 }) {
                    VmEvent::HostRequest {
                        id,
                        request:
                            HostRequest::Graphics {
                                command: GraphicsCommand::Created,
                                arguments,
                                ..
                            },
                    } => {
                        assert_eq!(arguments.len(), 1);
                        let id_value = arguments[0].as_int();
                        if mode == "drawg" && id_value == 8 {
                            saw_drawg_source = true;
                        }
                        let value = i64::from(id_value == 7);
                        runtime
                            .resume_host(id, HostResponse::Integer { value })
                            .unwrap();
                    }
                    VmEvent::HostRequest {
                        id,
                        request: HostRequest::SpriteCreated { name, .. },
                    } => {
                        assert_eq!(mode, "drawsprite");
                        assert_eq!(name, "S");
                        runtime
                            .resume_host(
                                id,
                                HostResponse::SpriteCreated {
                                    value: 0,
                                    generation: 1,
                                },
                            )
                            .unwrap();
                    }
                    VmEvent::HostRequest { request, .. } => {
                        panic!("unexpected graphics request after guard: {request:?}");
                    }
                    VmEvent::OutputBatch { ops } => output.extend(ops),
                    VmEvent::Yield => {}
                    VmEvent::Halt { .. } => {
                        halted = true;
                        break;
                    }
                    event => panic!("unexpected event: {event:?}"),
                }
                if restore {
                    runtime = Vm::restore(runtime.program.clone(), runtime.snapshot()).unwrap();
                }
            }
            assert!(halted, "{mode}, restore={restore}");
            if mode == "drawg" {
                assert!(saw_drawg_source, "GDRAWG did not guard source id 8");
            }
            assert_eq!(output_text(&output), "0\n0", "{mode}, restore={restore}");
        }
    }
}
