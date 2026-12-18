use brera_core::{EraString, color_from_name};

use crate::{OutputOp, Value, pure_builtin::BuiltinError, vm::TooltipState};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HtmlBase {
    pub alignment: String,
    pub font: Option<String>,
    pub style: u8,
    pub foreground: u32,
    pub default_foreground: u32,
    pub focus: u32,
    pub tooltip: TooltipState,
}

#[derive(Clone)]
struct HtmlState {
    alignment: String,
    font: Option<String>,
    style: u8,
    color: u32,
    button_color: Option<u32>,
    button: Option<Value>,
    button_tag: Option<bool>,
    clear_button: bool,
    clear_tooltip: bool,
    title: Option<String>,
    no_break: bool,
    position: Option<i32>,
}

#[derive(Clone, Default)]
struct HtmlLayoutState {
    content_started: bool,
    layout_closed: bool,
}

struct OpenTag {
    name: String,
    previous: HtmlState,
    previous_layout: HtmlLayoutState,
    division: Option<HtmlDivision>,
    button_group: Option<Value>,
}

struct HtmlDivision {
    x: (i32, bool),
    y: (i32, bool),
    width: (i32, bool),
    height: (i32, bool),
    depth: i32,
    color: Option<u32>,
    relative: bool,
    margin: Vec<(i32, bool)>,
    padding: Vec<(i32, bool)>,
    border: Vec<(i32, bool)>,
    radius: Vec<(i32, bool)>,
    border_colors: Vec<Option<u32>>,
    head: String,
    output_start: usize,
}

#[cfg(test)]
fn tag_split(value: &str) -> Option<Vec<String>> {
    tag_split_era(&value.into()).map(|parts| {
        parts
            .into_iter()
            .map(|part| part.to_string_lossy())
            .collect()
    })
}

pub(crate) fn tag_split_era(value: &EraString) -> Option<Vec<EraString>> {
    let units = value.to_utf16();
    let mut parts = Vec::new();
    let mut offset = 0;
    while offset < units.len() {
        let remaining = &units[offset..];
        let Some(open) = remaining.iter().position(|&unit| unit == b'<' as u16) else {
            parts.push(EraString::from_utf16(remaining.iter().copied()));
            break;
        };
        if open > 0 {
            parts.push(EraString::from_utf16(remaining[..open].iter().copied()));
            offset += open;
        }
        let remaining = &units[offset..];
        let close = find_tag_end_utf16(remaining)?;
        parts.push(EraString::from_utf16(remaining[..=close].iter().copied()));
        offset += close + 1;
    }
    Some(parts)
}

pub(crate) fn to_plain_text_era(
    value: &brera_core::EraString,
) -> Result<brera_core::EraString, BuiltinError> {
    let source = strip_tags_utf16(&value.to_utf16());
    unescape_utf16_units(&source)
}

fn strip_tags_utf16(value: &[u16]) -> Vec<u16> {
    let mut output = Vec::with_capacity(value.len());
    let mut offset = 0;
    while offset < value.len() {
        if value[offset] != '<' as u16 {
            output.push(value[offset]);
            offset += 1;
            continue;
        }
        let mut cursor = offset + 1;
        let mut end = None;
        while cursor < value.len() {
            if value[cursor] == b'<' as u16 {
                break;
            }
            if value[cursor] == b'>' as u16 {
                end = Some(cursor);
            }
            cursor += 1;
        }
        if let Some(end) = end {
            offset = end + 1;
        } else {
            output.push(value[offset]);
            offset += 1;
        }
    }
    output
}

fn unescape_utf16(value: &str) -> Result<brera_core::EraString, BuiltinError> {
    unescape_utf16_units(&value.encode_utf16().collect::<Vec<_>>())
}

fn unescape_utf16_units(value: &[u16]) -> Result<brera_core::EraString, BuiltinError> {
    let mut units = Vec::with_capacity(value.len());
    let mut offset = 0;
    while let Some(relative) = value[offset..].iter().position(|&unit| unit == '&' as u16) {
        let ampersand = offset + relative;
        units.extend(&value[offset..ampersand]);
        let rest = &value[ampersand + 1..];
        let Some(relative_end) = rest.iter().position(|&unit| unit == ';' as u16) else {
            return Err(error("character reference is missing its semicolon"));
        };
        if relative_end == 0 {
            return Err(error("character reference name is empty"));
        }
        let reference = String::from_utf16_lossy(&rest[..relative_end]);
        let lower = reference.to_ascii_lowercase();
        let decoded = match lower.as_str() {
            "nbsp" => ' ' as u16,
            "amp" => '&' as u16,
            "gt" => '>' as u16,
            "lt" => '<' as u16,
            "quot" => '"' as u16,
            "apos" => '\'' as u16,
            value if value.starts_with("#x") => u16::from_str_radix(&value[2..], 16)
                .map_err(|_| error(format!("invalid character reference &{reference};")))?,
            value if value.starts_with('#') => value[1..]
                .parse::<u16>()
                .map_err(|_| error(format!("invalid character reference &{reference};")))?,
            _ => return Err(error(format!("invalid character reference &{reference};"))),
        };
        units.push(decoded);
        offset = ampersand + relative_end + 2;
    }
    units.extend(&value[offset..]);
    Ok(brera_core::EraString::from_utf16(units))
}

pub(crate) fn render(value: &str, base: &HtmlBase) -> Result<Vec<OutputOp>, BuiltinError> {
    render_with(value, base, None)
}

pub(crate) fn render_lines(
    value: &str,
    base: &HtmlBase,
    force_newline: bool,
) -> Result<Vec<OutputOp>, BuiltinError> {
    render_with(value, base, Some(force_newline))
}

fn render_with(
    value: &str,
    base: &HtmlBase,
    finish_line: Option<bool>,
) -> Result<Vec<OutputOp>, BuiltinError> {
    let mut state = HtmlState {
        alignment: "LEFT".into(),
        font: None,
        style: 0,
        color: base.default_foreground,
        button_color: None,
        button: None,
        button_tag: None,
        clear_button: false,
        clear_tooltip: false,
        title: None,
        no_break: false,
        position: None,
    };
    let mut layout = HtmlLayoutState::default();
    let mut stack = Vec::<OpenTag>::new();
    let mut output = vec![OutputOp::Alignment {
        value: state.alignment.clone(),
    }];
    let mut offset = 0;
    while offset < value.len() {
        let remaining = &value[offset..];
        let Some(open) = remaining.find('<') else {
            emit_source_text(
                &mut output,
                &state,
                base,
                &mut layout,
                &unescape_utf16(remaining)?,
            )?;
            break;
        };
        if open > 0 {
            emit_source_text(
                &mut output,
                &state,
                base,
                &mut layout,
                &unescape_utf16(&remaining[..open])?,
            )?;
            offset += open;
        }
        let remaining = &value[offset..];
        if let Some(comment) = remaining.strip_prefix("<!--") {
            let Some(end) = comment.find("-->") else {
                return Err(html_error(
                    "E_HTML_TAG",
                    "HTML comment is missing its closing marker",
                ));
            };
            offset += end + 7;
            continue;
        }
        let Some(close) = find_tag_end(remaining) else {
            return Err(html_error("E_HTML_TAG", "HTML tag is missing '>'"));
        };
        apply_tag(
            &remaining[1..close],
            base,
            &mut state,
            &mut stack,
            &mut output,
            &mut layout,
        )?;
        offset += close + 1;
    }
    if let Some(tag) = stack
        .iter()
        .rev()
        .find(|tag| !matches!(tag.name.as_str(), "p" | "nobr"))
    {
        return Err(html_error(
            "E_HTML_TAG",
            format!("HTML tag <{}> is not closed", tag.name),
        ));
    }
    if let Some(force_newline) = finish_line {
        // Finalize HTML alignment before restoring the surrounding console state.
        let has_open_content = output
            .iter()
            .rev()
            .take_while(|op| !matches!(op, OutputOp::Newline))
            .any(|op| {
                matches!(
                    op,
                    OutputOp::Text { .. }
                        | OutputOp::PlainText { .. }
                        | OutputOp::Button { .. }
                        | OutputOp::Image { .. }
                        | OutputOp::Space { .. }
                        | OutputOp::Rectangle { .. }
                        | OutputOp::Division { .. }
                )
            });
        if force_newline || has_open_content {
            output.push(OutputOp::Newline);
        }
    }
    output.extend([
        OutputOp::Color {
            rgb: Some(base.foreground),
        },
        OutputOp::ButtonColor { rgb: None },
        OutputOp::Font {
            name: base.font.clone(),
        },
        OutputOp::Style {
            bits: i32::from(base.style),
        },
        OutputOp::Alignment {
            value: base.alignment.clone(),
        },
        OutputOp::NoBreak { enabled: false },
        OutputOp::Position { x: None },
    ]);
    Ok(output)
}

fn apply_tag(
    raw: &str,
    base: &HtmlBase,
    state: &mut HtmlState,
    stack: &mut Vec<OpenTag>,
    output: &mut Vec<OutputOp>,
    layout: &mut HtmlLayoutState,
) -> Result<(), BuiltinError> {
    let raw = raw.trim();
    let closing = raw.starts_with('/');
    let body = raw.strip_prefix('/').unwrap_or(raw).trim();
    let (name, attributes) = split_name(body);
    let name = name.to_ascii_lowercase();
    if closing {
        let position = if name == "div" {
            stack
                .last()
                .filter(|tag| tag.name == name)
                .map(|_| stack.len() - 1)
        } else {
            stack.iter().rposition(|tag| tag.name == name)
        };
        let Some(position) = position else {
            return Err(html_error(
                "E_HTML_TAG",
                format!("closing tag </{name}> has no matching opening tag"),
            ));
        };
        let open = stack.remove(position);
        let child_state = state.clone();
        if let Some(division) = open.division {
            let width = division.width.0.checked_abs().ok_or_else(|| {
                html_error("E_HTML_ATTRIBUTE", "div width magnitude is out of range")
            })?;
            let height = division.height.0.checked_abs().ok_or_else(|| {
                html_error("E_HTML_ATTRIBUTE", "div height magnitude is out of range")
            })?;
            let children = output.split_off(division.output_start);
            output.push(OutputOp::Division {
                x: division.x.0,
                x_px: division.x.1,
                y: division.y.0,
                y_px: division.y.1,
                width,
                width_px: division.width.1,
                height,
                height_px: division.height.1,
                depth: division.depth,
                color: division.color,
                relative: division.relative,
                margin: division.margin.iter().map(|value| value.0).collect(),
                margin_px: division.margin.iter().map(|value| value.1).collect(),
                padding: division.padding.iter().map(|value| value.0).collect(),
                padding_px: division.padding.iter().map(|value| value.1).collect(),
                border: division.border.iter().map(|value| value.0).collect(),
                border_px: division.border.iter().map(|value| value.1).collect(),
                radius: division.radius.iter().map(|value| value.0).collect(),
                radius_px: division.radius.iter().map(|value| value.1).collect(),
                border_colors: division.border_colors,
                head: division.head,
                ops: children,
            });
        }
        if open.button_group.is_some() {
            output.push(OutputOp::ButtonGroup { value: None });
        }
        let no_break = state.no_break;
        if matches!(name.as_str(), "p" | "nobr") {
            layout.layout_closed = true;
        }
        restore_closed_tag(state, &open.previous, &name);
        if name == "div" {
            layout.clone_from(&open.previous_layout);
            restore_division_state(output, &child_state, state);
        }
        if name != "div" && (state.no_break != no_break || name == "nobr") {
            output.push(OutputOp::NoBreak {
                enabled: state.no_break,
            });
        }
        return Ok(());
    }
    if layout.layout_closed && !matches!(name.as_str(), "br" | "img" | "shape" | "div") {
        return Err(html_error(
            "E_HTML_TAG",
            format!("<{name}> cannot follow a closing p or nobr tag"),
        ));
    }
    match name.as_str() {
        "br" => {
            if !layout.layout_closed {
                mark_layout_content(layout)?;
            }
            output.push(OutputOp::Newline);
        }
        "b" | "i" | "u" | "s" => {
            let bit = match name.as_str() {
                "b" => 1,
                "i" => 2,
                "s" => 4,
                "u" => 8,
                _ => unreachable!(),
            };
            if state.style & bit != 0 {
                return Err(html_error(
                    "E_HTML_TAG",
                    format!("{name} tags cannot be nested"),
                ));
            }
            push_tag(stack, &name, state);
            state.style |= bit;
        }
        "p" => {
            let attributes = parse_attributes(attributes)?;
            open_layout_tag("p", stack, layout)?;
            if attributes.len() != 1 || !attributes.contains_key("align") {
                return Err(html_error(
                    "E_HTML_ATTRIBUTE",
                    "p tag requires exactly one align attribute",
                ));
            }
            push_tag(stack, &name, state);
            if let Some(value) = attributes.get("align") {
                state.alignment = match value.to_ascii_uppercase().as_str() {
                    "LEFT" => "LEFT",
                    "CENTER" => "CENTER",
                    "RIGHT" => "RIGHT",
                    _ => {
                        return Err(html_error(
                            "E_HTML_ATTRIBUTE",
                            format!("invalid paragraph alignment {value}"),
                        ));
                    }
                }
                .into();
            }
            output.push(OutputOp::Alignment {
                value: state.alignment.clone(),
            });
        }
        "nobr" => {
            if !attributes.trim().is_empty() {
                return Err(html_error("E_HTML_ATTRIBUTE", "nobr tag has no attributes"));
            }
            open_layout_tag("nobr", stack, layout)?;
            push_tag(stack, &name, state);
            state.no_break = true;
            output.push(OutputOp::NoBreak { enabled: true });
        }
        "font" => {
            let attributes = parse_attributes(attributes)?;
            push_tag(stack, &name, state);
            if let Some(value) = attributes
                .get("face")
                .or_else(|| attributes.get("fontname"))
            {
                state.font = Some(value.clone());
            }
            if let Some(value) = attributes.get("color") {
                state.color = parse_color(value)?;
            }
            if let Some(value) = attributes.get("bcolor") {
                state.button_color = Some(parse_color(value)?);
            }
        }
        "button" => {
            let attributes = parse_attributes(attributes)?;
            validate_button_attributes(&attributes, true)?;
            ensure_button_tag_not_nested(state, "button")?;
            let value = if state.clear_button {
                None
            } else {
                attributes.get("value").map(|value| {
                    value
                        .parse::<i64>()
                        .map_or_else(|_| Value::String(value.clone()), Value::Int)
                })
            };
            push_tag(stack, &name, state);
            if let Some(value) = value.as_ref() {
                output.push(OutputOp::ButtonGroup {
                    value: Some(value.clone()),
                });
                stack
                    .last_mut()
                    .expect("button tag was just pushed")
                    .button_group = Some(value.clone());
            }
            state.button_tag = Some(true);
            state.button = value;
            state.title = if state.clear_tooltip {
                None
            } else {
                attributes.get("title").cloned()
            };
            state.position = parse_position(attributes.get("pos"), "button", state)?;
        }
        "nonbutton" => {
            let attributes = parse_attributes(attributes)?;
            validate_button_attributes(&attributes, false)?;
            ensure_button_tag_not_nested(state, "nonbutton")?;
            push_tag(stack, &name, state);
            state.button_tag = Some(false);
            state.button = None;
            state.title = if state.clear_tooltip {
                None
            } else {
                attributes.get("title").cloned()
            };
            state.position = parse_position(attributes.get("pos"), "nonbutton", state)?;
        }
        "clearbutton" => {
            let attributes = parse_attributes(attributes)?;
            if state.clear_button {
                return Err(html_error(
                    "E_HTML_TAG",
                    "clearbutton tags cannot be nested",
                ));
            }
            for (attribute, value) in &attributes {
                if attribute != "notooltip"
                    || !matches!(value.to_ascii_lowercase().as_str(), "true" | "false")
                {
                    return Err(html_error(
                        "E_HTML_ATTRIBUTE",
                        format!("invalid clearbutton attribute {attribute}={value}"),
                    ));
                }
            }
            push_tag(stack, &name, state);
            state.clear_button = true;
            state.clear_tooltip = attributes
                .get("notooltip")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if state.clear_tooltip {
                state.title = None;
            }
        }
        "img" => {
            let attributes = parse_attributes(attributes)?;
            let source = required_attribute(&attributes, "src", "img")?.to_owned();
            let button_source = attributes.get("srcb").cloned();
            let mapping_source = attributes.get("srcm").cloned();
            let height = parse_mixed_number(attributes.get("height"), "height")?;
            let width = parse_mixed_number(attributes.get("width"), "width")?;
            let y = parse_mixed_number(attributes.get("ypos"), "ypos")?;
            for attribute in attributes.keys() {
                if !matches!(
                    attribute.as_str(),
                    "src" | "srcb" | "srcm" | "height" | "width" | "ypos"
                ) {
                    return Err(html_error(
                        "E_HTML_ATTRIBUTE",
                        format!("img tag does not support attribute {attribute}"),
                    ));
                }
            }
            emit_tooltip_start(output, state, base);
            output.push(OutputOp::NoBreak {
                enabled: state.no_break,
            });
            output.push(OutputOp::Alignment {
                value: state.alignment.clone(),
            });
            output.push(OutputOp::Position { x: state.position });
            output.push(OutputOp::Image {
                alt: image_alt(
                    &source,
                    button_source.as_deref(),
                    mapping_source.as_deref(),
                    height,
                    width,
                    y,
                ),
                source,
                button_source,
                mapping_source,
                height: height.0,
                height_px: height.1,
                width: width.0,
                width_px: width.1,
                y: y.0,
                y_px: y.1,
                value: state.button.clone(),
            });
            emit_tooltip_end(output, state, base);
        }
        "shape" => {
            let attributes = parse_attributes(attributes)?;
            let shape = required_attribute(&attributes, "type", "shape")?;
            let params = required_attribute(&attributes, "param", "shape")?;
            for attribute in attributes.keys() {
                if !matches!(attribute.as_str(), "type" | "param" | "color" | "bcolor") {
                    return Err(html_error(
                        "E_HTML_ATTRIBUTE",
                        format!("shape tag does not support attribute {attribute}"),
                    ));
                }
            }
            let params = params
                .split(',')
                .map(|value| parse_mixed_value(value.trim(), "shape parameter"))
                .collect::<Result<Vec<_>, _>>()?;
            let color = attributes
                .get("color")
                .map_or(Ok(base.default_foreground), |value| parse_color(value))?;
            let button_color = attributes
                .get("bcolor")
                .map_or(Ok(base.focus), |value| parse_color(value))?;
            emit_tooltip_start(output, state, base);
            output.push(OutputOp::NoBreak {
                enabled: state.no_break,
            });
            output.push(OutputOp::Position { x: state.position });
            match shape.to_ascii_lowercase().as_str() {
                "space" if params.len() == 1 => {
                    if let Some(value) = state.button.as_ref() {
                        // Keep space-only buttons in BINPUT's existing value tracker.
                        output.push(OutputOp::Button {
                            label: "".into(),
                            value: value.clone(),
                        });
                    }
                    output.push(OutputOp::Space {
                        width: params[0].0,
                        width_px: params[0].1,
                    });
                }
                "rect" if params.len() == 1 && params[0].0 > 0 => {
                    output.push(OutputOp::Rectangle {
                        x: 0,
                        x_px: false,
                        y: 0,
                        y_px: false,
                        width: params[0].0,
                        width_px: params[0].1,
                        height: 100,
                        height_px: false,
                        color,
                        button_color,
                        alt: shape_alt(
                            shape,
                            &params,
                            color,
                            attributes.contains_key("color"),
                            button_color,
                            base,
                        ),
                        value: state.button.clone(),
                    });
                }
                "rect"
                    if params.len() == 4
                        && params[0].0 >= 0
                        && params[2].0 > 0
                        && params[3].0 > 0 =>
                {
                    output.push(OutputOp::Rectangle {
                        x: params[0].0,
                        x_px: params[0].1,
                        y: params[1].0,
                        y_px: params[1].1,
                        width: params[2].0,
                        width_px: params[2].1,
                        height: params[3].0,
                        height_px: params[3].1,
                        color,
                        button_color,
                        alt: shape_alt(
                            shape,
                            &params,
                            color,
                            attributes.contains_key("color"),
                            button_color,
                            base,
                        ),
                        value: state.button.clone(),
                    });
                }
                _ => emit_shape_error(
                    output,
                    state,
                    base,
                    &shape_alt(
                        shape,
                        &params,
                        color,
                        attributes.contains_key("color"),
                        button_color,
                        base,
                    ),
                ),
            }
            emit_tooltip_end(output, state, base);
        }
        "div" => {
            open_division(attributes, base, state, stack, output.len(), layout)?;
        }
        "" => return Err(html_error("E_HTML_TAG", "HTML tag name is empty")),
        _ => {
            return Err(html_error(
                "E_HTML_TAG_UNSUPPORTED",
                format!("unsupported HTML tag <{name}>"),
            ));
        }
    }
    Ok(())
}

fn restore_closed_tag(state: &mut HtmlState, previous: &HtmlState, name: &str) {
    match name {
        "b" => state.style &= !1,
        "i" => state.style &= !2,
        "s" => state.style &= !4,
        "u" => state.style &= !8,
        "p" | "nobr" => {}
        "font" => {
            state.font.clone_from(&previous.font);
            state.color = previous.color;
            state.button_color = previous.button_color;
        }
        "button" | "nonbutton" => {
            state.button.clone_from(&previous.button);
            state.button_tag = previous.button_tag;
            state.title.clone_from(&previous.title);
            state.position = previous.position;
        }
        "clearbutton" => {
            state.button.clone_from(&previous.button);
            state.button_tag = previous.button_tag;
            state.clear_button = previous.clear_button;
            state.clear_tooltip = previous.clear_tooltip;
            state.title.clone_from(&previous.title);
        }
        "div" => *state = previous.clone(),
        _ => unreachable!("validated HTML closing tag"),
    }
}

fn restore_division_state(output: &mut Vec<OutputOp>, child: &HtmlState, outer: &HtmlState) {
    if child.color != outer.color {
        output.push(OutputOp::Color {
            rgb: Some(outer.color),
        });
    }
    if child.button_color != outer.button_color {
        output.push(OutputOp::ButtonColor {
            rgb: outer.button_color,
        });
    }
    if child.font != outer.font {
        output.push(OutputOp::Font {
            name: outer.font.clone(),
        });
    }
    if child.style != outer.style {
        output.push(OutputOp::Style {
            bits: i32::from(outer.style),
        });
    }
    if child.alignment != outer.alignment {
        output.push(OutputOp::Alignment {
            value: outer.alignment.clone(),
        });
    }
    if child.no_break != outer.no_break {
        output.push(OutputOp::NoBreak {
            enabled: outer.no_break,
        });
    }
    if child.position != outer.position {
        output.push(OutputOp::Position { x: outer.position });
    }
}

fn emit_shape_error(output: &mut Vec<OutputOp>, state: &HtmlState, base: &HtmlBase, text: &str) {
    output.extend([
        OutputOp::Color {
            rgb: Some(base.default_foreground),
        },
        OutputOp::ButtonColor { rgb: None },
        OutputOp::Font { name: None },
        OutputOp::Style { bits: 0 },
        OutputOp::NoBreak {
            enabled: state.no_break,
        },
        OutputOp::Position { x: state.position },
    ]);
    output.push(state.button.clone().map_or_else(
        || OutputOp::PlainText {
            text: text.to_owned().into(),
        },
        |value| OutputOp::Button {
            label: text.to_owned().into(),
            value,
        },
    ));
}

fn open_division(
    raw_attributes: &str,
    base: &HtmlBase,
    state: &mut HtmlState,
    stack: &mut Vec<OpenTag>,
    output_start: usize,
    layout: &mut HtmlLayoutState,
) -> Result<(), BuiltinError> {
    if stack.iter().any(|tag| tag.division.is_some()) {
        return Err(html_error("E_HTML_TAG", "div tags cannot be nested"));
    }
    if stack
        .iter()
        .any(|tag| matches!(tag.name.as_str(), "button" | "nonbutton"))
    {
        return Err(html_error(
            "E_HTML_TAG",
            "div tags cannot be opened inside button or nonbutton tags",
        ));
    }
    let attributes = parse_attributes(raw_attributes)?;
    for attribute in attributes.keys() {
        if !matches!(
            attribute.as_str(),
            "xpos"
                | "ypos"
                | "width"
                | "height"
                | "size"
                | "rect"
                | "depth"
                | "color"
                | "display"
                | "margin"
                | "padding"
                | "border"
                | "radius"
                | "bcolor"
        ) {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("div tag does not support attribute {attribute}"),
            ));
        }
    }
    let mut x = parse_mixed_number(attributes.get("xpos"), "xpos")?;
    let mut y = parse_mixed_number(attributes.get("ypos"), "ypos")?;
    let mut width = attributes
        .get("width")
        .map(|value| parse_mixed_value(value, "width"))
        .transpose()?;
    let mut height = attributes
        .get("height")
        .map(|value| parse_mixed_value(value, "height"))
        .transpose()?;
    if let Some(value) = attributes.get("size") {
        let values = parse_mixed_list(value, "size", 2)?;
        width = values.first().copied();
        height = values.get(1).copied();
    }
    if let Some(value) = attributes.get("rect") {
        let values = parse_mixed_list(value, "rect", 4)?;
        x = values[0];
        y = values[1];
        width = values.get(2).copied();
        height = values.get(3).copied();
    }
    let width = width
        .ok_or_else(|| html_error("E_HTML_ATTRIBUTE", "div tag requires a width attribute"))?;
    let height = height
        .ok_or_else(|| html_error("E_HTML_ATTRIBUTE", "div tag requires a height attribute"))?;
    let depth = attributes.get("depth").map_or(Ok(0), |value| {
        value
            .parse::<i32>()
            .map_err(|_| html_error("E_HTML_ATTRIBUTE", format!("invalid depth value {value}")))
    })?;
    let color = attributes
        .get("color")
        .map(|value| parse_color(value))
        .transpose()?;
    let relative = match attributes
        .get("display")
        .map(|value| value.to_ascii_lowercase())
    {
        None => true,
        Some(value) if value == "relative" => true,
        Some(value) if value == "absolute" => false,
        Some(value) => {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("invalid div display value {value}"),
            ));
        }
    };
    let margin = parse_optional_quad(attributes.get("margin"), "margin")?;
    let padding = parse_optional_quad(attributes.get("padding"), "padding")?;
    let border = parse_optional_quad(attributes.get("border"), "border")?;
    let radius = parse_optional_quad(attributes.get("radius"), "radius")?;
    let border_colors = parse_optional_color_quad(attributes.get("bcolor"))?;
    let head = division_head(
        x,
        y,
        width,
        height,
        depth,
        color,
        relative,
        &margin,
        &padding,
        &border,
        &radius,
        &border_colors,
    );
    stack.push(OpenTag {
        name: "div".into(),
        previous: state.clone(),
        previous_layout: layout.clone(),
        division: Some(HtmlDivision {
            x,
            y,
            width,
            height,
            depth,
            color,
            relative,
            margin,
            padding,
            border,
            radius,
            border_colors,
            head,
            output_start,
        }),
        button_group: None,
    });
    let clear_button = state.clear_button;
    let clear_tooltip = state.clear_tooltip;
    *state = HtmlState {
        alignment: "LEFT".into(),
        font: None,
        style: 0,
        color: base.default_foreground,
        button_color: None,
        button: None,
        button_tag: None,
        clear_button,
        clear_tooltip,
        title: None,
        no_break: false,
        position: None,
    };
    *layout = HtmlLayoutState::default();
    Ok(())
}

fn validate_button_attributes(
    attributes: &std::collections::HashMap<String, String>,
    button: bool,
) -> Result<(), BuiltinError> {
    for (attribute, value) in attributes {
        match attribute.as_str() {
            "value" if button => {}
            "title" => {}
            "pos" if value.parse::<i32>().is_ok() => {}
            _ => {
                return Err(html_error(
                    "E_HTML_ATTRIBUTE",
                    format!(
                        "{} tag does not support attribute {attribute}",
                        if button { "button" } else { "nonbutton" }
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn parse_position(
    value: Option<&String>,
    tag: &str,
    state: &HtmlState,
) -> Result<Option<i32>, BuiltinError> {
    if value.is_some() && (state.alignment != "LEFT" || !state.no_break) {
        return Err(html_error(
            "E_HTML_ATTRIBUTE",
            format!("{tag} pos requires left alignment inside nobr"),
        ));
    }
    value
        .map(|value| {
            value.parse::<i32>().map_err(|_| {
                html_error(
                    "E_HTML_ATTRIBUTE",
                    format!("invalid {tag} pos value {value}"),
                )
            })
        })
        .transpose()
}

fn open_layout_tag(
    name: &str,
    stack: &[OpenTag],
    layout: &HtmlLayoutState,
) -> Result<(), BuiltinError> {
    let division = stack.iter().rposition(|tag| tag.name == "div");
    let local_stack = division.map_or(stack, |position| &stack[position + 1..]);
    let valid_position = match name {
        "p" => local_stack.is_empty(),
        "nobr" => local_stack.is_empty() || (local_stack.len() == 1 && local_stack[0].name == "p"),
        _ => false,
    };
    if layout.content_started || !valid_position {
        return Err(html_error(
            "E_HTML_TAG",
            format!("<{name}> must appear before the first content"),
        ));
    }
    Ok(())
}

fn mark_layout_content(layout: &mut HtmlLayoutState) -> Result<(), BuiltinError> {
    if layout.layout_closed {
        return Err(html_error(
            "E_HTML_TAG",
            "content cannot follow a closing p or nobr tag",
        ));
    }
    layout.content_started = true;
    Ok(())
}

fn required_attribute<'a>(
    attributes: &'a std::collections::HashMap<String, String>,
    name: &str,
    tag: &str,
) -> Result<&'a str, BuiltinError> {
    attributes.get(name).map(String::as_str).ok_or_else(|| {
        html_error(
            "E_HTML_ATTRIBUTE",
            format!("{tag} tag requires a {name} attribute"),
        )
    })
}

fn parse_mixed_number(value: Option<&String>, name: &str) -> Result<(i32, bool), BuiltinError> {
    let Some(value) = value else {
        return Ok((0, false));
    };
    parse_mixed_value(value, name)
}

fn parse_mixed_value(value: &str, name: &str) -> Result<(i32, bool), BuiltinError> {
    let px = value
        .get(value.len().saturating_sub(2)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("px"));
    let digits = if px { &value[..value.len() - 2] } else { value };
    digits
        .trim()
        .parse::<i32>()
        .map(|number| (number, px))
        .map_err(|_| html_error("E_HTML_ATTRIBUTE", format!("invalid {name} value {value}")))
}

fn parse_mixed_list(
    value: &str,
    name: &str,
    expected: usize,
) -> Result<Vec<(i32, bool)>, BuiltinError> {
    let values = value
        .split(',')
        .map(|value| parse_mixed_value(value.trim(), name))
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != expected {
        return Err(html_error(
            "E_HTML_ATTRIBUTE",
            format!("{name} requires {expected} values"),
        ));
    }
    Ok(values)
}

fn parse_optional_quad(
    value: Option<&String>,
    name: &str,
) -> Result<Vec<(i32, bool)>, BuiltinError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    expand_quad(
        value
            .split(',')
            .map(|value| parse_mixed_value(value.trim(), name))
            .collect::<Result<Vec<_>, _>>()?,
        name,
    )
}

fn parse_optional_color_quad(value: Option<&String>) -> Result<Vec<Option<u32>>, BuiltinError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    expand_quad(
        value
            .split(',')
            .map(|value| parse_color(value.trim()).map(Some))
            .collect::<Result<Vec<_>, _>>()?,
        "bcolor",
    )
}

fn expand_quad<T: Copy>(values: Vec<T>, name: &str) -> Result<Vec<T>, BuiltinError> {
    match values.as_slice() {
        [all] => Ok(vec![*all; 4]),
        [vertical, horizontal] => Ok(vec![*vertical, *horizontal, *vertical, *horizontal]),
        [top, horizontal, bottom] => Ok(vec![*top, *horizontal, *bottom, *horizontal]),
        [top, right, bottom, left] => Ok(vec![*top, *right, *bottom, *left]),
        _ => Err(html_error(
            "E_HTML_ATTRIBUTE",
            format!("{name} requires between one and four values"),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn division_head(
    x: (i32, bool),
    y: (i32, bool),
    width: (i32, bool),
    height: (i32, bool),
    depth: i32,
    color: Option<u32>,
    relative: bool,
    margin: &[(i32, bool)],
    padding: &[(i32, bool)],
    border: &[(i32, bool)],
    radius: &[(i32, bool)],
    border_colors: &[Option<u32>],
) -> String {
    let mut head = format!(
        "<div xpos='{}' ypos='{}' width='{}' height='{}'",
        mixed_text(x),
        mixed_text(y),
        mixed_text(width),
        mixed_text(height)
    );
    if depth != 0 {
        head.push_str(&format!(" depth='{depth}'"));
    }
    if let Some(color) = color {
        head.push_str(&format!(" color='#{color:06X}'"));
    }
    if !relative {
        head.push_str(" display='absolute'");
    }
    for (name, values) in [
        ("margin", margin),
        ("padding", padding),
        ("border", border),
        ("radius", radius),
    ] {
        if !values.is_empty() {
            head.push_str(&format!(" {name}='{}'", mixed_quad_text(values)));
        }
    }
    if !border_colors.is_empty() {
        let colors = border_colors
            .iter()
            .map(|color| color.map_or_else(String::new, |color| format!("#{color:06X}")))
            .collect::<Vec<_>>()
            .join(",");
        head.push_str(&format!(" bcolor='{colors}'"));
    }
    head.push('>');
    head
}

fn mixed_text(value: (i32, bool)) -> String {
    format!("{}{}", value.0, if value.1 { "px" } else { "" })
}

fn mixed_quad_text(values: &[(i32, bool)]) -> String {
    values
        .iter()
        .map(|value| mixed_text(*value))
        .collect::<Vec<_>>()
        .join(",")
}

fn shape_alt(
    shape: &str,
    params: &[(i32, bool)],
    color: u32,
    color_explicit: bool,
    button_color: u32,
    base: &HtmlBase,
) -> String {
    let params = params
        .iter()
        .map(|(value, px)| format!("{value}{}", if *px { "px" } else { "" }))
        .collect::<Vec<_>>()
        .join(", ");
    let mut value = format!(
        "<shape type='{}' param='{params}'",
        shape.to_ascii_lowercase()
    );
    if color_explicit {
        value.push_str(&format!(" color='#{color:06X}'"));
    }
    if button_color != base.focus {
        value.push_str(&format!(" bcolor='#{button_color:06X}'"));
    }
    value.push('>');
    value
}

fn image_alt(
    source: &str,
    button_source: Option<&str>,
    mapping_source: Option<&str>,
    height: (i32, bool),
    width: (i32, bool),
    y: (i32, bool),
) -> String {
    let mut value = format!("<img src='{source}'");
    if let Some(source) = button_source {
        value.push_str(&format!(" srcb='{source}'"));
    }
    if let Some(source) = mapping_source {
        value.push_str(&format!(" srcm='{source}'"));
    }
    for (name, (number, px)) in [("height", height), ("width", width), ("ypos", y)] {
        if number != 0 {
            value.push_str(&format!(" {name}='{number}{}'", if px { "px" } else { "" }));
        }
    }
    value.push('>');
    value
}

fn emit_source_text(
    output: &mut Vec<OutputOp>,
    state: &HtmlState,
    base: &HtmlBase,
    layout: &mut HtmlLayoutState,
    text: &brera_core::EraString,
) -> Result<(), BuiltinError> {
    if text.is_empty() {
        return Ok(());
    }
    mark_layout_content(layout)?;
    emit_text(output, state, base, text);
    Ok(())
}

fn emit_text(
    output: &mut Vec<OutputOp>,
    state: &HtmlState,
    base: &HtmlBase,
    text: &brera_core::EraString,
) {
    match text {
        brera_core::EraString::Utf8(value) => {
            for (index, part) in value.split('\n').enumerate() {
                if index > 0 {
                    output.push(OutputOp::Newline);
                }
                emit_text_part(output, state, base, part.to_owned().into());
            }
        }
        brera_core::EraString::Utf16(units) => emit_text_units(output, state, base, units),
    }
}

fn emit_text_units(output: &mut Vec<OutputOp>, state: &HtmlState, base: &HtmlBase, units: &[u16]) {
    let mut part = Vec::new();
    for &unit in units {
        if unit == b'\n' as u16 {
            emit_text_part(
                output,
                state,
                base,
                brera_core::EraString::from_utf16(std::mem::take(&mut part)),
            );
            output.push(OutputOp::Newline);
        } else {
            part.push(unit);
        }
    }
    emit_text_part(output, state, base, brera_core::EraString::from_utf16(part));
}

fn emit_text_part(
    output: &mut Vec<OutputOp>,
    state: &HtmlState,
    base: &HtmlBase,
    text: brera_core::EraString,
) {
    if text.is_empty() {
        return;
    }
    emit_tooltip_start(output, state, base);
    output.extend([
        OutputOp::NoBreak {
            enabled: state.no_break,
        },
        OutputOp::Alignment {
            value: state.alignment.clone(),
        },
        OutputOp::Color {
            rgb: Some(state.color),
        },
        OutputOp::ButtonColor {
            rgb: state.button_color,
        },
        OutputOp::Font {
            name: state.font.clone(),
        },
        OutputOp::Style {
            bits: i32::from(state.style),
        },
        OutputOp::Position { x: state.position },
    ]);
    output.push(match state.button.as_ref() {
        Some(value) => OutputOp::Button {
            label: text.clone(),
            value: value.clone(),
        },
        None => OutputOp::PlainText { text },
    });
    emit_tooltip_end(output, state, base);
}

fn emit_tooltip_start(output: &mut Vec<OutputOp>, state: &HtmlState, base: &HtmlBase) {
    let Some(content) = state.title.as_ref().filter(|content| !content.is_empty()) else {
        return;
    };
    output.push(OutputOp::Tooltip {
        content: Some(content.clone()),
        image: base.tooltip.image,
        custom: base.tooltip.custom,
        foreground: base.tooltip.foreground,
        background: base.tooltip.background,
        delay: base.tooltip.delay,
        duration: base.tooltip.duration,
        font: base.tooltip.font.clone(),
        font_size: base.tooltip.font_size,
        format: base.tooltip.format,
    });
}

fn emit_tooltip_end(output: &mut Vec<OutputOp>, state: &HtmlState, base: &HtmlBase) {
    if state.title.as_ref().is_none_or(String::is_empty) {
        return;
    }
    output.push(OutputOp::Tooltip {
        content: None,
        image: base.tooltip.image,
        custom: base.tooltip.custom,
        foreground: base.tooltip.foreground,
        background: base.tooltip.background,
        delay: base.tooltip.delay,
        duration: base.tooltip.duration,
        font: base.tooltip.font.clone(),
        font_size: base.tooltip.font_size,
        format: base.tooltip.format,
    });
}

fn push_tag(stack: &mut Vec<OpenTag>, name: &str, state: &HtmlState) {
    stack.push(OpenTag {
        name: name.into(),
        previous: state.clone(),
        previous_layout: HtmlLayoutState::default(),
        division: None,
        button_group: None,
    });
}

fn ensure_button_tag_not_nested(state: &HtmlState, name: &str) -> Result<(), BuiltinError> {
    if state.button_tag.is_some() {
        return Err(html_error(
            "E_HTML_TAG",
            format!("<button> or <nonbutton> tag is being nested in <{name}>"),
        ));
    }
    Ok(())
}

fn split_name(value: &str) -> (&str, &str) {
    value
        .find(char::is_whitespace)
        .map_or((value, ""), |offset| (&value[..offset], &value[offset..]))
}

fn find_tag_end(value: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (offset, character) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote.is_some() && character == '\\' {
            escaped = true;
            continue;
        }
        match quote {
            Some(delimiter) if character == delimiter => quote = None,
            Some(_) => {}
            None if matches!(character, '\'' | '"') => quote = Some(character),
            None if character == '>' => return Some(offset),
            None => {}
        }
    }
    None
}

fn find_tag_end_utf16(value: &[u16]) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (offset, &unit) in value.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote.is_some() && unit == b'\\' as u16 {
            escaped = true;
            continue;
        }
        match quote {
            Some(delimiter) if unit == delimiter => quote = None,
            Some(_) => {}
            None if unit == b'\'' as u16 || unit == b'"' as u16 => quote = Some(unit),
            None if unit == b'>' as u16 => return Some(offset),
            None => {}
        }
    }
    None
}

fn parse_attributes(
    value: &str,
) -> Result<std::collections::HashMap<String, String>, BuiltinError> {
    let mut attributes = std::collections::HashMap::new();
    let mut value = value.trim();
    while !value.is_empty() {
        let name_end = value
            .find(|character: char| character.is_whitespace() || character == '=')
            .unwrap_or(value.len());
        if name_end == 0 {
            return Err(html_error("E_HTML_ATTRIBUTE", "invalid HTML attribute"));
        }
        let name = value[..name_end].to_ascii_lowercase();
        value = value[name_end..].trim_start();
        if !value.starts_with('=') {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("attribute {name} requires a value"),
            ));
        }
        value = value[1..].trim_start();
        let quote = value.chars().next().ok_or_else(|| {
            html_error(
                "E_HTML_ATTRIBUTE",
                format!("attribute {name} requires a quoted value"),
            )
        })?;
        if !matches!(quote, '\'' | '"') {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("attribute {name} requires a quoted value"),
            ));
        }
        let content = &value[quote.len_utf8()..];
        let mut decoded = String::new();
        let mut end = None;
        let mut escaped = false;
        for (offset, character) in content.char_indices() {
            if escaped {
                match character {
                    's' => decoded.push(' '),
                    'S' => decoded.push('\u{3000}'),
                    't' => decoded.push('\t'),
                    'n' => decoded.push('\n'),
                    '\n' => {}
                    _ => decoded.push(character),
                }
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote {
                end = Some(offset);
                break;
            } else {
                decoded.push(character);
            }
        }
        if escaped {
            return Err(error("character escape is missing its character"));
        }
        let Some(end) = end else {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("attribute {name} has no closing quote"),
            ));
        };
        if attributes
            .insert(name.clone(), unescape(&decoded)?)
            .is_some()
        {
            return Err(html_error(
                "E_HTML_ATTRIBUTE",
                format!("attribute {name} is specified more than once"),
            ));
        }
        value = content[end + quote.len_utf8()..].trim_start();
    }
    Ok(attributes)
}

fn parse_color(value: &str) -> Result<u32, BuiltinError> {
    value
        .strip_prefix('#')
        .map(|digits| {
            digits
                .strip_prefix("0x")
                .or_else(|| digits.strip_prefix("0X"))
                .unwrap_or(digits)
        })
        .filter(|digits| !digits.is_empty())
        .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        .filter(|color| *color <= 0x00ff_ffff)
        .or_else(|| color_from_name(value))
        .ok_or_else(|| html_error("E_HTML_ATTRIBUTE", format!("invalid HTML color {value}")))
}

fn unescape(value: &str) -> Result<String, BuiltinError> {
    let value = unescape_utf16(value)?;
    String::from_utf16(&value.to_utf16())
        .map_err(|_| error("character reference contains an unpaired UTF-16 surrogate"))
}

fn error(message: impl Into<String>) -> BuiltinError {
    html_error("E_HTML_REFERENCE", message)
}

fn html_error(code: &'static str, message: impl Into<String>) -> BuiltinError {
    BuiltinError {
        code,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use crate::{OutputOp, Value, vm::TooltipState};

    use super::{HtmlBase, parse_color, render, render_lines, tag_split, to_plain_text_era};

    fn to_plain_text(value: &str) -> Result<brera_core::EraString, super::BuiltinError> {
        to_plain_text_era(&brera_core::EraString::from(value))
    }

    #[test]
    fn parses_emuera_variable_width_hex_colors() {
        assert_eq!(parse_color("#0").unwrap(), 0);
        assert_eq!(parse_color("#f").unwrap(), 0x0f);
        assert_eq!(parse_color("#123456").unwrap(), 0x123456);
        assert_eq!(parse_color("#0xD5DEDF").unwrap(), 0xD5DEDF);
        assert_eq!(parse_color("#0XD5DEDF").unwrap(), 0xD5DEDF);
        assert!(parse_color("#").is_err());
        assert!(parse_color("#0x").is_err());
        assert!(parse_color("#1000000").is_err());
        assert!(parse_color("#0x1000000").is_err());
        assert!(parse_color("#xyz").is_err());
    }

    #[test]
    fn splits_tags_without_validating_them() {
        assert_eq!(
            tag_split("<p align='right'>a<!--x-->b</p>"),
            Some(vec![
                "<p align='right'>".into(),
                "a".into(),
                "<!--x-->".into(),
                "b".into(),
                "</p>".into(),
            ])
        );
        assert_eq!(tag_split("a<tag"), None);
        assert_eq!(tag_split(""), Some(Vec::new()));
    }

    #[test]
    fn tag_boundaries_ignore_quoted_and_escaped_delimiters() {
        assert_eq!(
            tag_split("<font face='a>b'>x</font>"),
            Some(vec![
                "<font face='a>b'>".into(),
                "x".into(),
                "</font>".into(),
            ])
        );
        let output = render("<font face='a\\'b>c'>x</font>", &test_base()).unwrap();
        assert!(output.contains(&OutputOp::Font {
            name: Some("a'b>c".into()),
        }));
    }

    #[test]
    fn strips_tags_and_decodes_references() {
        assert_eq!(
            to_plain_text("<b>A&amp;</b>&#66;&#x43;&nbsp;").unwrap(),
            brera_core::EraString::from("A&BC ")
        );
        assert_eq!(
            to_plain_text("a<broken").unwrap(),
            brera_core::EraString::from("a<broken")
        );
        assert!(to_plain_text("&unknown;").is_err());
        assert_eq!(to_plain_text("&#xD800;").unwrap().to_utf16(), [0xd800]);
    }

    #[test]
    fn strips_tags_without_lossy_raw_utf16_conversion() {
        let input = brera_core::EraString::from_utf16([
            b'A' as u16,
            '<' as u16,
            b'b' as u16,
            '>' as u16,
            0xd800,
            '<' as u16,
            b'/' as u16,
            b'b' as u16,
            '>' as u16,
            b'B' as u16,
        ]);
        assert_eq!(
            to_plain_text_era(&input).unwrap().to_utf16(),
            [b'A' as u16, 0xd800, b'B' as u16]
        );
    }

    #[test]
    fn renders_utf16_entities_without_losing_surrogates() {
        let base = test_base();
        let output = render("&#xD83D;&#xDE00;", &base).unwrap();
        assert!(output.contains(&OutputOp::PlainText {
            text: "😀".into()
        }));

        let output = render("&#xD800;", &base).unwrap();
        assert!(output.contains(&OutputOp::PlainText {
            text: brera_core::EraString::from_utf16([0xd800])
        }));
    }

    #[test]
    fn accepts_surrounding_whitespace_in_mixed_numbers() {
        let output = render(
            "<div width=' 100 ' height=' 20 '>x</div><img src='x' width=' 24px' height=' 10 '> ",
            &test_base(),
        )
        .unwrap();
        assert!(output.iter().any(|operation| matches!(
            operation,
            OutputOp::Division {
                width: 100,
                height: 20,
                ..
            }
        )));
        assert!(render("<img src='x' width='24px '>", &test_base()).is_err());
    }

    #[test]
    fn graphics_do_not_close_line_head_layout_window() {
        for html in [
            "<img src='x'><nobr>x</nobr>",
            "<shape type='space' param='10'><nobr>x</nobr>",
            "<div width='100' height='20'>x</div><p align='right'>y</p>",
            "<p align='left'></p><img src='x'>",
        ] {
            render(html, &test_base()).unwrap_or_else(|error| panic!("{html}: {error:?}"));
        }
    }

    #[test]
    fn preserves_layout_state_after_explicit_closing_tags() {
        let output = render("<nobr></nobr><img src='x'>", &test_base()).unwrap();
        let image = output
            .iter()
            .position(|operation| matches!(operation, OutputOp::Image { .. }))
            .expect("missing image output");
        assert!(output[..image].contains(&OutputOp::NoBreak { enabled: true }));

        let output = render("<p align='right'>A</p><img src='x'>", &test_base()).unwrap();
        let image = output
            .iter()
            .position(|operation| matches!(operation, OutputOp::Image { .. }))
            .expect("missing image output");
        assert!(output[..image].contains(&OutputOp::Alignment {
            value: "RIGHT".into()
        }));
    }

    #[test]
    fn renders_text_styles_and_buttons_as_typed_ops() {
        let output = render(
            "<p align='center'><b>A</b><button value='7'>B</button></p>",
            &HtmlBase {
                alignment: "RIGHT".into(),
                font: Some("runtime".into()),
                style: 2,
                foreground: 1,
                default_foreground: 3,
                focus: 4,
                tooltip: Default::default(),
            },
        )
        .unwrap();
        assert!(output.contains(&OutputOp::PlainText { text: "A".into() }));
        assert!(output.contains(&OutputOp::Button {
            label: "B".into(),
            value: Value::Int(7),
        }));
        let groups = output
            .iter()
            .filter_map(|op| match op {
                OutputOp::ButtonGroup { value } => Some(value.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(groups, [Some(Value::Int(7)), None]);
        assert!(output.contains(&OutputOp::Alignment {
            value: "RIGHT".into(),
        }));
        assert_eq!(output.last(), Some(&OutputOp::Position { x: None }));
    }

    #[test]
    fn font_tags_restore_inherited_and_surrounding_fonts() {
        let mut base = test_base();
        let html = "before<font face='one'>outer<font face='two'>inner</font>outer</font>after";
        for surrounding in [None, Some("game".to_owned())] {
            base.font = surrounding.clone();
            let ops = render(html, &base).unwrap();
            let mut current = None;
            let mut texts = Vec::new();
            for op in ops {
                match op {
                    OutputOp::Font { name } => current = name,
                    OutputOp::PlainText { text } => {
                        texts.push((text.to_string_lossy(), current.clone()))
                    }
                    _ => {}
                }
            }
            assert_eq!(
                texts,
                vec![
                    ("before".into(), None),
                    ("outer".into(), Some("one".into())),
                    ("inner".into(), Some("two".into())),
                    ("outer".into(), Some("one".into())),
                    ("after".into(), None),
                ]
            );
            assert_eq!(current, surrounding);
        }
    }

    #[test]
    fn closes_font_button_and_style_states_independently() {
        let base = HtmlBase {
            alignment: "LEFT".into(),
            font: Some("runtime".into()),
            style: 0,
            foreground: 0xffffff,
            default_foreground: 0xffffff,
            focus: 0x00ff00,
            tooltip: Default::default(),
        };
        let output = render(
            "<font color='#123456'><button value='7'>A</font>B</button>C",
            &base,
        )
        .unwrap();
        assert!(output.contains(&OutputOp::Button {
            label: "A".into(),
            value: Value::Int(7),
        }));
        assert!(output.contains(&OutputOp::Button {
            label: "B".into(),
            value: Value::Int(7),
        }));
        assert!(output.contains(&OutputOp::PlainText { text: "C".into() }));

        let output = render("<b><i>A</b>B</i>", &base).unwrap();
        let styles = output
            .iter()
            .filter_map(|op| match op {
                OutputOp::Style { bits } => Some(*bits),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(styles.windows(2).any(|pair| pair == [3, 2]));
    }

    #[test]
    fn restores_button_color_after_html_without_leaking_bcolor() {
        let output = render("<font bcolor='#123456'>A</font>B", &test_base()).unwrap();
        let button_colors = output
            .iter()
            .filter_map(|operation| match operation {
                OutputOp::ButtonColor { rgb } => Some(*rgb),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(
            button_colors,
            [Some(0x123456), None, None],
            "HTML button color must not leak into ordinary following text"
        );
    }

    #[test]
    fn rejects_nested_style_tags() {
        let base = HtmlBase {
            alignment: "LEFT".into(),
            font: None,
            style: 0,
            foreground: 0,
            default_foreground: 0,
            focus: 0,
            tooltip: Default::default(),
        };
        for tag in ["b", "i", "u", "s"] {
            assert_eq!(
                render(&format!("<{tag}><{tag}>x</{tag}></{tag}>"), &base)
                    .unwrap_err()
                    .code,
                "E_HTML_TAG"
            );
        }
    }

    #[test]
    fn renders_images_and_space_as_typed_ops() {
        let output = render(
            "<button value='7'><img src='x' srcb='y' srcm='m' height='150' width='24px' ypos='-10'></button><shape type='space' param='50'>",
            &HtmlBase {
                alignment: "LEFT".into(),
                font: None,
                style: 0,
                foreground: 0,
                default_foreground: 0,
                focus: 0,
                tooltip: Default::default(),
            },
        )
        .unwrap();
        assert!(output.contains(&OutputOp::Image {
            source: "x".into(),
            button_source: Some("y".into()),
            mapping_source: Some("m".into()),
            height: 150,
            height_px: false,
            width: 24,
            width_px: true,
            y: -10,
            y_px: false,
            alt: "<img src='x' srcb='y' srcm='m' height='150' width='24px' ypos='-10'>".into(),
            value: Some(Value::Int(7)),
        }));
        assert!(output.contains(&OutputOp::Space {
            width: 50,
            width_px: false,
        }));
        assert!(
            render(
                "<shape type='rect' param='10px, -20, 300, 100' color='#123456'>",
                &HtmlBase {
                    alignment: "LEFT".into(),
                    font: None,
                    style: 0,
                    foreground: 0,
                    default_foreground: 0,
                    focus: 0xabcdef,
                    tooltip: Default::default(),
                },
            )
            .unwrap()
            .contains(&OutputOp::Rectangle {
                x: 10,
                x_px: true,
                y: -20,
                y_px: false,
                width: 300,
                width_px: false,
                height: 100,
                height_px: false,
                color: 0x123456,
                button_color: 0xabcdef,
                alt: "<shape type='rect' param='10px, -20, 300, 100' color='#123456'>".into(),
                value: None,
            })
        );
    }

    #[test]
    fn renders_unimplemented_shapes_as_error_parts() {
        let output = render(
            "<shape type='polygon' param='100'>",
            &HtmlBase {
                alignment: "LEFT".into(),
                font: None,
                style: 0,
                foreground: 0,
                default_foreground: 0,
                focus: 0,
                tooltip: Default::default(),
            },
        )
        .unwrap();
        assert!(output.contains(&OutputOp::PlainText {
            text: "<shape type='polygon' param='100'>".into(),
        }));
    }

    #[test]
    fn renders_divisions_as_nested_typed_ops() {
        let output = render(
            "<div rect='-10px,5,200,80px' depth='-1' color='#503030' display='relative' padding='1px,2px' border='3px' bcolor='#112233'><nobr><button value='3' pos='12'>B</button></nobr></div>",
            &HtmlBase {
                alignment: "LEFT".into(),
                font: None,
                style: 0,
                foreground: 0,
                default_foreground: 0,
                focus: 0,
                tooltip: Default::default(),
            },
        )
        .unwrap();
        let Some(OutputOp::Division {
            x,
            x_px,
            y,
            width,
            height,
            height_px,
            depth,
            color,
            padding,
            padding_px,
            border,
            border_colors,
            ops,
            ..
        }) = output
            .iter()
            .find(|operation| matches!(operation, OutputOp::Division { .. }))
        else {
            panic!("missing division output");
        };
        assert_eq!(
            (*x, *x_px, *y, *width, *height, *height_px),
            (-10, true, 5, 200, 80, true)
        );
        assert_eq!((*depth, *color), (-1, Some(0x503030)));
        assert_eq!(padding, &[1, 2, 1, 2]);
        assert_eq!(padding_px, &[true; 4]);
        assert_eq!(border, &[3; 4]);
        assert_eq!(border_colors, &[Some(0x112233); 4]);
        assert!(ops.contains(&OutputOp::Button {
            label: "B".into(),
            value: Value::Int(3),
        }));
        assert!(ops.contains(&OutputOp::Position { x: Some(12) }));
    }

    #[test]
    fn rejects_unrepresentable_division_dimensions() {
        for attributes in [
            "width='-2147483648px' height='1px'",
            "width='1px' height='-2147483648px'",
        ] {
            let error = render(&format!("<div {attributes}>x</div>"), &test_base()).unwrap_err();
            assert_eq!(error.code, "E_HTML_ATTRIBUTE");
        }
        for size in [-1, 1, i32::MAX] {
            let ops = render(
                &format!("<div width='{size}px' height='{size}px'>x</div>"),
                &test_base(),
            )
            .unwrap();
            assert!(ops.iter().any(|op| matches!(op, OutputOp::Division { width, height, .. } if *width == size.abs() && *height == size.abs())));
        }
    }

    #[test]
    fn rejects_nested_divisions() {
        let error = render(
            "<div size='100,100'><div size='50,50'>X</div></div>",
            &HtmlBase {
                alignment: "LEFT".into(),
                font: None,
                style: 0,
                foreground: 0,
                default_foreground: 0,
                focus: 0,
                tooltip: Default::default(),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "E_HTML_TAG");
    }

    #[test]
    fn rejects_divisions_inside_button_tags() {
        let base = test_base();
        for html in [
            "<button value='1'><div size='100,100'>X</div></button>",
            "<nonbutton><div size='100,100'>X</div></nonbutton>",
            "<button value='1'><font color='#123456'><div size='100,100'>X</div></font></button>",
        ] {
            let error = render(html, &base).unwrap_err();
            assert_eq!(error.code, "E_HTML_TAG", "accepted {html}");
        }
    }

    #[test]
    fn keeps_paragraph_layout_local_to_divisions() {
        let output = render(
            "<div width='200px' height='100px'><p align='right'>A</p></div>",
            &test_base(),
        )
        .unwrap();
        let Some(OutputOp::Division { ops, .. }) = output
            .iter()
            .find(|operation| matches!(operation, OutputOp::Division { .. }))
        else {
            panic!("missing division output");
        };
        assert!(ops.contains(&OutputOp::Alignment {
            value: "RIGHT".into()
        }));
        assert!(ops.contains(&OutputOp::PlainText { text: "A".into() }));
    }

    #[test]
    fn divisions_reset_html_state_and_restore_outer_state() {
        let output = render(
            "<font color='#123456'><div width='100' height='20'>inside</div><button value='1'>after</button></font>",
            &test_base(),
        )
        .unwrap();
        let division_index = output
            .iter()
            .position(|operation| matches!(operation, OutputOp::Division { .. }))
            .expect("missing division output");
        let Some(OutputOp::Division { ops, .. }) = output.get(division_index) else {
            unreachable!();
        };
        assert!(ops.contains(&OutputOp::Color { rgb: Some(0) }));
        assert!(
            !ops.iter()
                .any(|operation| matches!(operation, OutputOp::Button { .. }))
        );
        assert!(output[division_index + 1..].contains(&OutputOp::Color {
            rgb: Some(0x123456)
        }));
        assert!(output.contains(&OutputOp::Button {
            label: "after".into(),
            value: Value::Int(1),
        }));

        let output = render(
            "<nobr><div width='100' height='20'>inside</div>after</nobr>",
            &test_base(),
        )
        .unwrap();
        let division = output
            .iter()
            .find_map(|operation| match operation {
                OutputOp::Division { ops, .. } => Some(ops),
                _ => None,
            })
            .expect("missing division output");
        assert!(division.contains(&OutputOp::NoBreak { enabled: false }));
        assert!(output.contains(&OutputOp::NoBreak { enabled: true }));
    }

    #[test]
    fn enforces_line_head_tags_and_nobr_position_rules() {
        let base = HtmlBase {
            alignment: "LEFT".into(),
            font: None,
            style: 0,
            foreground: 0,
            default_foreground: 0,
            focus: 0,
            tooltip: Default::default(),
        };
        let output = render("<p align='left'><nobr>A<br>B", &base).unwrap();
        assert!(output.contains(&OutputOp::NoBreak { enabled: true }));
        assert_eq!(output.last(), Some(&OutputOp::Position { x: None }));

        let output = render("<p align='center'>A</p><br>", &base).unwrap();
        assert!(output.contains(&OutputOp::Newline));

        for html in [
            "A<nobr>B</nobr>",
            "<p>A</p>",
            "<p align='left'>A</p>B",
            "<button pos='10'>A</button>",
            "<p align='right'><nobr><button pos='10'>A</button></nobr></p>",
        ] {
            assert!(render(html, &base).is_err(), "accepted {html}");
        }
    }

    #[test]
    fn clearbutton_disables_nested_button_values() {
        let base = HtmlBase {
            alignment: "LEFT".into(),
            font: None,
            style: 0,
            foreground: 0,
            default_foreground: 0,
            focus: 0,
            tooltip: Default::default(),
        };
        let output = render(
            "<button>plain</button><clearbutton><button value='7'>disabled</button></clearbutton>",
            &base,
        )
        .unwrap();
        assert!(output.contains(&OutputOp::PlainText {
            text: "plain".into(),
        }));
        assert!(output.contains(&OutputOp::PlainText {
            text: "disabled".into(),
        }));
        assert!(
            !output
                .iter()
                .any(|op| matches!(op, OutputOp::Button { .. }))
        );
        assert!(
            !output
                .iter()
                .any(|op| matches!(op, OutputOp::ButtonGroup { .. }))
        );
        assert_eq!(
            render(
                "<clearbutton><clearbutton>x</clearbutton></clearbutton>",
                &base
            )
            .unwrap_err()
            .code,
            "E_HTML_TAG"
        );
    }

    #[test]
    fn html_text_cannot_become_automatic_choices() {
        let output = render(
            "<nonbutton>[7] disabled</nonbutton><clearbutton>[8] literal</clearbutton>[9] ordinary",
            &test_base(),
        )
        .unwrap();
        assert!(output.contains(&OutputOp::PlainText {
            text: "[7] disabled".into(),
        }));
        assert!(output.contains(&OutputOp::PlainText {
            text: "[8] literal".into(),
        }));
        assert!(output.contains(&OutputOp::PlainText {
            text: "[9] ordinary".into(),
        }));
    }

    #[test]
    fn keeps_space_only_buttons_in_the_choice_generation() {
        let output = render(
            "<button value='8'><shape type='space' param='50'></button>",
            &test_base(),
        )
        .unwrap();
        let group_start = output
            .iter()
            .position(|op| {
                matches!(
                    op,
                    OutputOp::ButtonGroup {
                        value: Some(Value::Int(8))
                    }
                )
            })
            .expect("button group start");
        let empty_button = output
            .iter()
            .position(|op| {
                matches!(
                    op,
                    OutputOp::Button {
                        label,
                        value: Value::Int(8)
                    } if label.is_empty()
                )
            })
            .expect("space-only button segment");
        let space = output
            .iter()
            .position(|op| matches!(op, OutputOp::Space { width: 50, .. }))
            .expect("space segment");
        let group_end = output
            .iter()
            .position(|op| matches!(op, OutputOp::ButtonGroup { value: None }))
            .expect("button group end");
        assert!(group_start < empty_button && empty_button < space && space < group_end);

        let empty = render("<button value='9'></button>", &test_base()).unwrap();
        assert!(!empty.iter().any(|op| {
            matches!(
                op,
                OutputOp::Button {
                    value: Value::Int(9),
                    ..
                }
            )
        }));
    }

    #[test]
    fn clearbutton_preserves_an_outer_explicit_button() {
        let output = render(
            "<button value='8'>A<clearbutton>B</clearbutton>C</button>D",
            &test_base(),
        )
        .unwrap();
        for text in ["A", "B", "C"] {
            assert!(output.contains(&OutputOp::Button {
                label: text.into(),
                value: Value::Int(8),
            }));
        }
        assert!(output.contains(&OutputOp::PlainText { text: "D".into() }));
        assert_eq!(
            output
                .iter()
                .filter(|op| matches!(op, OutputOp::ButtonGroup { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn rejects_nested_button_and_nonbutton_tags() {
        let base = test_base();
        for html in [
            "<button value='1'><button value='2'>nested</button></button>",
            "<button value='1'><nonbutton>nested</nonbutton></button>",
            "<nonbutton><button value='1'>nested</button></nonbutton>",
        ] {
            let error = render(html, &base).unwrap_err();
            assert_eq!(error.code, "E_HTML_TAG", "accepted {html}");
        }
    }

    #[test]
    fn preserves_button_tooltips_and_honors_notooltip() {
        let base = HtmlBase {
            tooltip: TooltipState {
                custom: true,
                foreground: 0x112233,
                background: 0x445566,
                delay: 20,
                duration: 30,
                font: "tooltips".into(),
                font_size: 14,
                format: 2,
                ..Default::default()
            },
            ..test_base()
        };
        let output = render(
            "<button value='1' title='tip'>A</button><clearbutton notooltip='true'><nonbutton title='hidden'>B</nonbutton></clearbutton>",
            &base,
        )
        .unwrap();
        assert!(output.contains(&OutputOp::Tooltip {
            content: Some("tip".into()),
            image: false,
            custom: true,
            foreground: 0x112233,
            background: 0x445566,
            delay: 20,
            duration: 30,
            font: "tooltips".into(),
            font_size: 14,
            format: 2,
        }));
        assert!(!output.iter().any(
            |op| matches!(op, OutputOp::Tooltip { content: Some(value), .. } if value == "hidden")
        ));
    }

    #[test]
    fn finalizes_html_alignment_before_restoring_console_state() {
        let mut base = test_base();
        base.alignment = "RIGHT".into();
        for alignment in ["left", "center", "right"] {
            for content in [
                "text",
                "<img src='test' width='100px' height='100px'>",
                "<shape type='space' param='100px'>",
                "<shape type='rect' param='100px'>",
            ] {
                for closing in ["", "</nobr></p>"] {
                    let html = format!("<p align='{alignment}'><nobr>{content}{closing}");
                    for force_newline in [false, true] {
                        let output = render_lines(&html, &base, force_newline).unwrap();
                        let mut active = base.alignment.as_str();
                        let mut lines = Vec::new();
                        for op in &output {
                            match op {
                                OutputOp::Alignment { value } => active = value,
                                OutputOp::Newline => lines.push(active),
                                _ => {}
                            }
                        }
                        assert_eq!(lines, [alignment.to_uppercase()], "{html}");
                        assert_eq!(active, "RIGHT");
                    }
                    assert!(!render(&html, &base).unwrap().contains(&OutputOp::Newline));
                }
            }
        }
        let output = render_lines("<shape type='rect' param='100px'>", &base, true).unwrap();
        assert_eq!(
            output.first(),
            Some(&OutputOp::Alignment {
                value: "LEFT".into()
            })
        );
    }

    #[test]
    fn island_finalization_does_not_add_empty_lines() {
        let base = test_base();
        for (html, expected) in [
            ("", 0),
            ("<!--empty-->", 0),
            ("<br>", 1),
            ("<p align='center'>A<br>B</p>", 2),
            ("<p align='center'>A</p><br>", 1),
        ] {
            let output = render_lines(html, &base, false).unwrap();
            assert_eq!(
                output
                    .iter()
                    .filter(|op| matches!(op, OutputOp::Newline))
                    .count(),
                expected,
                "{html}"
            );
        }
    }

    fn test_base() -> HtmlBase {
        HtmlBase {
            alignment: "LEFT".into(),
            font: None,
            style: 0,
            foreground: 0,
            default_foreground: 0,
            focus: 0,
            tooltip: Default::default(),
        }
    }
}
