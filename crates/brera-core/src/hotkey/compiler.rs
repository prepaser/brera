use crate::{Diagnostic, ProgramSource, SourceId};
use brera_model::{HotkeyExpression, HotkeyInstruction, HotkeyProgram, Span};

pub(crate) fn compile(
    source: &ProgramSource,
    source_id: SourceId,
) -> Result<HotkeyProgram, Diagnostic> {
    let lines = source.text.lines().collect::<Vec<_>>();
    if lines.len() < 2 || lines.first().is_none_or(|line| *line != "@HOTKEY(KEY)") {
        return Err(error(
            source_id,
            1,
            "HOTKEY.ERB must begin with @HOTKEY(KEY)",
        ));
    }
    let mut code = Vec::new();
    let mut blocks = Vec::new();
    let mut pending_sif = None;
    for (offset, raw) in lines.iter().enumerate().skip(1) {
        let line_number = offset as u32 + 1;
        let line = raw.split_once(';').map_or(*raw, |(head, _)| head).trim();
        if line.is_empty() {
            continue;
        }
        let preceding_sif = pending_sif.take();
        if let Some(rest) = line.strip_prefix("IF ") {
            let expression = parse_expression(rest, source_id, line_number)?;
            blocks.push(code.len());
            code.push(HotkeyInstruction::JumpIfFalse {
                target: 0,
                expression,
                span: Span::line(source_id, line_number, line.len()),
            });
        } else if let Some(rest) = line.strip_prefix("SIF ") {
            let expression = parse_expression(rest, source_id, line_number)?;
            pending_sif = Some(code.len());
            code.push(HotkeyInstruction::JumpIfFalse {
                target: 0,
                expression,
                span: Span::line(source_id, line_number, line.len()),
            });
        } else if let Some(rest) = line.strip_prefix("RETURN ") {
            code.push(HotkeyInstruction::Return {
                expression: parse_expression(rest, source_id, line_number)?,
                span: Span::line(source_id, line_number, line.len()),
            });
        } else if line == "ENDIF" {
            let Some(jump) = blocks.pop() else {
                return Err(error(source_id, line_number, "ENDIF has no matching IF"));
            };
            patch_jump(&mut code, jump);
        } else {
            return Err(error(
                source_id,
                line_number,
                format!("unsupported HOTKEY.ERB statement: {line}"),
            ));
        }
        if let Some(jump) = preceding_sif {
            patch_jump(&mut code, jump);
        }
        if code.len() > crate::MAX_COMPILE_INSTRUCTIONS {
            return Err(Diagnostic::error(
                "E_COMPILE_LIMIT",
                format!(
                    "instruction count exceeds the supported {} limit",
                    crate::MAX_COMPILE_INSTRUCTIONS
                ),
                Span::line(source_id, line_number, line.len()),
            ));
        }
    }
    if let Some(jump) = pending_sif {
        patch_jump(&mut code, jump);
    }
    if !blocks.is_empty() {
        return Err(error(
            source_id,
            lines.len().max(1) as u32,
            "HOTKEY.ERB IF block is missing ENDIF",
        ));
    }
    Ok(HotkeyProgram { code })
}

fn patch_jump(code: &mut [HotkeyInstruction], index: usize) {
    let target = code.len() as u32;
    if let Some(HotkeyInstruction::JumpIfFalse { target: slot, .. }) = code.get_mut(index) {
        *slot = target;
    }
}

fn parse_expression(
    source: &str,
    source_id: SourceId,
    line: u32,
) -> Result<HotkeyExpression, Diagnostic> {
    if let Some(name) = source.strip_prefix("KEY == KEYS:") {
        let Some(value) = key_value(name.trim()) else {
            return Err(error(source_id, line, format!("unknown HOTKEY key {name}")));
        };
        return Ok(HotkeyExpression::KeyEquals { value });
    }
    if let Some(state) = source.strip_prefix("STATE:") {
        if let Some((index, value)) = state.split_once(" == ") {
            return Ok(HotkeyExpression::StateEquals {
                index: parse_index(index, source_id, line)?,
                value: value
                    .trim()
                    .parse()
                    .map_err(|_| error(source_id, line, "invalid HOTKEY state value"))?,
            });
        }
        return Ok(HotkeyExpression::StateGet {
            index: parse_index(state, source_id, line)?,
        });
    }
    Ok(HotkeyExpression::Number {
        value: source
            .trim()
            .parse()
            .map_err(|_| error(source_id, line, "invalid HOTKEY integer"))?,
    })
}

fn parse_index(source: &str, source_id: SourceId, line: u32) -> Result<u32, Diagnostic> {
    source
        .trim()
        .parse()
        .map_err(|_| error(source_id, line, "invalid HOTKEY state index"))
}

fn key_value(source: &str) -> Option<i32> {
    let mut value = 0;
    for name in source.split(',').map(str::trim) {
        value |= match name {
            "None" => 0,
            "Shift" => 0x1_0000,
            "Control" => 0x2_0000,
            "Alt" => 0x4_0000,
            "KeyCode" => 0xffff,
            "Modifiers" => -0x1_0000,
            name if name.len() == 1 => {
                let byte = name.as_bytes()[0];
                if byte.is_ascii_alphabetic() {
                    i32::from(byte.to_ascii_uppercase())
                } else {
                    return None;
                }
            }
            name if name.len() == 2 && name.starts_with('D') => {
                let byte = name.as_bytes()[1];
                if byte.is_ascii_digit() {
                    i32::from(byte)
                } else {
                    return None;
                }
            }
            name if name.starts_with("NumPad") => 0x60 + suffix_number(name, "NumPad", 0, 9)?,
            name if name.starts_with('F') => 0x6f + suffix_number(name, "F", 1, 24)?,
            "Back" => 0x08,
            "Tab" => 0x09,
            "LineFeed" => 0x0a,
            "Clear" => 0x0c,
            "Enter" | "Return" => 0x0d,
            "ShiftKey" => 0x10,
            "ControlKey" => 0x11,
            "Menu" => 0x12,
            "Pause" => 0x13,
            "CapsLock" | "Capital" => 0x14,
            "KanaMode" | "HanguelMode" | "HangulMode" => 0x15,
            "JunjaMode" => 0x17,
            "FinalMode" => 0x18,
            "HanjaMode" | "KanjiMode" => 0x19,
            "Escape" => 0x1b,
            "IMEConvert" => 0x1c,
            "IMENonconvert" => 0x1d,
            "IMEAccept" => 0x1e,
            "IMEModeChange" => 0x1f,
            "Space" => 0x20,
            "PageUp" | "Prior" => 0x21,
            "PageDown" | "Next" => 0x22,
            "End" => 0x23,
            "Home" => 0x24,
            "Left" => 0x25,
            "Up" => 0x26,
            "Right" => 0x27,
            "Down" => 0x28,
            "Select" => 0x29,
            "Print" => 0x2a,
            "Execute" => 0x2b,
            "PrintScreen" | "Snapshot" => 0x2c,
            "Insert" => 0x2d,
            "Delete" => 0x2e,
            "Help" => 0x2f,
            "LWin" => 0x5b,
            "RWin" => 0x5c,
            "Apps" => 0x5d,
            "Sleep" => 0x5f,
            "Multiply" => 0x6a,
            "Add" => 0x6b,
            "Separator" => 0x6c,
            "Subtract" => 0x6d,
            "Decimal" => 0x6e,
            "Divide" => 0x6f,
            "NumLock" => 0x90,
            "Scroll" => 0x91,
            "LShiftKey" => 0xa0,
            "RShiftKey" => 0xa1,
            "LControlKey" => 0xa2,
            "RControlKey" => 0xa3,
            "LMenu" => 0xa4,
            "RMenu" => 0xa5,
            "BrowserBack" => 0xa6,
            "BrowserForward" => 0xa7,
            "BrowserRefresh" => 0xa8,
            "BrowserStop" => 0xa9,
            "BrowserSearch" => 0xaa,
            "BrowserFavorites" => 0xab,
            "BrowserHome" => 0xac,
            "VolumeMute" => 0xad,
            "VolumeDown" => 0xae,
            "VolumeUp" => 0xaf,
            "MediaNextTrack" => 0xb0,
            "MediaPreviousTrack" => 0xb1,
            "MediaStop" => 0xb2,
            "MediaPlayPause" => 0xb3,
            "LaunchMail" => 0xb4,
            "SelectMedia" => 0xb5,
            "LaunchApplication1" => 0xb6,
            "LaunchApplication2" => 0xb7,
            "Oem1" | "OemSemicolon" => 0xba,
            "Oemplus" => 0xbb,
            "Oemcomma" => 0xbc,
            "OemMinus" => 0xbd,
            "OemPeriod" => 0xbe,
            "Oem2" | "OemQuestion" => 0xbf,
            "Oem3" | "Oemtilde" => 0xc0,
            "Oem4" | "OemOpenBrackets" => 0xdb,
            "Oem5" | "OemPipe" => 0xdc,
            "Oem6" | "OemCloseBrackets" => 0xdd,
            "Oem7" | "OemQuotes" => 0xde,
            "Oem8" => 0xdf,
            "Oem102" | "OemBackslash" => 0xe2,
            "ProcessKey" => 0xe5,
            "Packet" => 0xe7,
            "Attn" => 0xf6,
            "Crsel" => 0xf7,
            "Exsel" => 0xf8,
            "EraseEof" => 0xf9,
            "Play" => 0xfa,
            "Zoom" => 0xfb,
            "NoName" => 0xfc,
            "Pa1" => 0xfd,
            "OemClear" => 0xfe,
            _ => return None,
        };
    }
    Some(value)
}

fn suffix_number(source: &str, prefix: &str, minimum: i32, maximum: i32) -> Option<i32> {
    let value = source.strip_prefix(prefix)?.parse::<i32>().ok()?;
    (value >= minimum && value <= maximum).then_some(value)
}

fn error(source: SourceId, line: u32, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error("E_HOTKEY_SOURCE", message, Span::line(source, line, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(text: &str) -> ProgramSource {
        ProgramSource {
            path: "HOTKEY.ERB".into(),
            text: text.into(),
            layer: 0,
        }
    }

    #[test]
    fn compiles_the_emuee_example_subset() {
        let program = compile(
            &source("@HOTKEY(KEY)\nIF STATE:0 == 1\n SIF KEY == KEYS:Control, D\n  RETURN STATE:1\nENDIF\nRETURN -1\n"),
            3,
        )
        .unwrap();
        assert_eq!(program.code.len(), 4);
        assert!(matches!(
            program.code[0],
            HotkeyInstruction::JumpIfFalse { target: 3, .. }
        ));
        assert!(matches!(
            program.code[1],
            HotkeyInstruction::JumpIfFalse { target: 3, .. }
        ));
    }

    #[test]
    fn rejects_invalid_source_with_a_span() {
        let diagnostic = compile(&source("@HOTKEY(KEY)\nELSE\n"), 7).unwrap_err();
        assert_eq!(diagnostic.code, "E_HOTKEY_SOURCE");
        assert_eq!(diagnostic.span, Span::line(7, 2, 1));

        let diagnostic = compile(&source("@HOTKEY(KEY)\n"), 8).unwrap_err();
        assert_eq!(diagnostic.span, Span::line(8, 1, 1));
    }

    #[test]
    fn accepts_zero_based_numpad_and_one_based_function_keys() {
        assert_eq!(key_value("NumPad0"), Some(0x60));
        assert_eq!(key_value("F1"), Some(0x70));
        assert_eq!(key_value("F24"), Some(0x87));
        assert_eq!(key_value("F0"), None);
    }
}
