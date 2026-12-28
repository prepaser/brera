use super::*;

#[path = "expression_continuation_calls.rs"]
mod calls;
#[path = "expression_continuation_characters.rs"]
mod characters;
#[path = "expression_continuation_collections.rs"]
mod collections;
#[path = "expression_continuation_console.rs"]
mod console;
#[path = "expression_continuation_host.rs"]
mod host;
#[path = "expression_continuation_storage.rs"]
mod storage;
#[path = "expression_continuation_variables.rs"]
mod variables;
#[path = "expression_continuation_xml.rs"]
mod xml;

impl Vm {
    pub(super) fn start_print_data(
        &mut self,
        expressions: Vec<ExprCode>,
        newline: bool,
        wait: bool,
        kana: bool,
        default_color: bool,
        span: Span,
    ) -> Option<VmEvent> {
        let first = expressions.first().cloned().into_iter().collect();
        let next = usize::from(!expressions.is_empty());
        self.start_values_expression(
            first,
            ExpressionContinuation::PrintData {
                expressions,
                next,
                newline,
                wait,
                kana,
                default_color,
            },
            span,
        )
    }

    fn values_to_text(values: Vec<Value>) -> brera_core::EraString {
        if values.len() == 1 {
            return match values.into_iter().next().expect("one print value") {
                Value::Text(text) => text,
                Value::Int(value) => value.to_string().into(),
                Value::Empty => brera_core::EraString::new(),
            };
        }
        values
            .into_iter()
            .fold(brera_core::EraString::new(), |text, value| {
                text.concat_owned(value.into_era_string())
            })
    }

    pub(super) fn finish_values_expression(
        &mut self,
        values: Vec<Value>,
        continuation: ExpressionContinuation,
        span: Span,
    ) -> Option<VmEvent> {
        match continuation {
            ExpressionContinuation::Print {
                newline,
                kana,
                default_color,
            } => {
                let text = Self::values_to_text(values);
                let text = self.print_text(text, kana);
                let restore_color = self.begin_default_color(default_color);
                self.output.push(OutputOp::Text { text });
                if newline {
                    self.output.push(OutputOp::Newline);
                }
                self.end_default_color(restore_color);
                None
            }
            ExpressionContinuation::PrintSingle {
                kana,
                default_color,
            } => {
                let text = Self::values_to_text(values);
                if !text.is_empty() {
                    let text = self.print_text(text, kana);
                    let restore_color = self.begin_default_color(default_color);
                    if !self.output.line_is_empty() {
                        self.output.push(OutputOp::Newline);
                    }
                    self.output.push(OutputOp::SingleLine { text });
                    self.end_default_color(restore_color);
                }
                None
            }
            ExpressionContinuation::PrintButton { column } => {
                let [label, value] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "PRINTBUTTON continuation requires two values",
                        span,
                    ));
                };
                let label = brera_core::EraString::from_utf16(
                    label
                        .as_era_string()
                        .to_utf16()
                        .into_iter()
                        .filter(|unit| *unit != b'\n' as u16)
                        .collect::<Vec<_>>(),
                );
                if let Some(right) = column {
                    self.push_column(label, right, Some(value.clone()));
                } else if !label.is_empty() {
                    self.output.push(OutputOp::Button {
                        label,
                        value: value.clone(),
                    });
                }
                None
            }
            ExpressionContinuation::HtmlPrint { to_buffer } => {
                let expected = if to_buffer { 2 } else { 1 };
                if values.len() != expected {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "HTML_PRINT continuation has an invalid value count",
                        span,
                    ));
                }
                let to_buffer = to_buffer && values[1].as_int() != 0;
                if values[0].as_string().is_empty() {
                    return None;
                }
                let base = crate::html::HtmlBase {
                    alignment: self.alignment.clone(),
                    font: self.font_explicit.then(|| self.font_name.clone()),
                    style: self.font_style,
                    foreground: self.foreground_color,
                    default_foreground: self.program.project_config.foreground_color,
                    focus: self.program.project_config.focus_color,
                    tooltip: self.tooltip.clone(),
                };
                let rendered = if to_buffer {
                    crate::html::render(&values[0].as_string(), &base)
                } else {
                    crate::html::render_lines(&values[0].as_string(), &base, true)
                };
                let ops = match rendered {
                    Ok(ops) => ops,
                    Err(error) => return Some(self.fault(error.code, &error.message, span)),
                };
                if !to_buffer && !self.output.line_is_empty() {
                    self.output.push(OutputOp::Newline);
                }
                self.output.extend(ops);
                None
            }
            ExpressionContinuation::HtmlPrintIsland => {
                let [value] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "HTML_PRINT_ISLAND continuation requires one value",
                        span,
                    ));
                };
                if value.as_string().is_empty() {
                    return None;
                }
                let base = crate::html::HtmlBase {
                    alignment: self.alignment.clone(),
                    font: self.font_explicit.then(|| self.font_name.clone()),
                    style: self.font_style,
                    foreground: self.foreground_color,
                    default_foreground: self.program.project_config.foreground_color,
                    focus: self.program.project_config.focus_color,
                    tooltip: self.tooltip.clone(),
                };
                match crate::html::render_lines(&value.as_string(), &base, false) {
                    Ok(ops) => self.output.push(OutputOp::HtmlIsland { ops }),
                    Err(error) => return Some(self.fault(error.code, &error.message, span)),
                }
                None
            }
            ExpressionContinuation::PrintImage { pixels } => {
                if values.len() != pixels.len() || values.is_empty() {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "PRINT_IMG continuation has an invalid value layout",
                        span,
                    ));
                }
                let Value::Text(source) = &values[0] else {
                    return Some(self.fault(
                        "E_PRINT_IMG_NAME_TYPE",
                        "PRINT_IMG sprite name must be a string",
                        span,
                    ));
                };
                let mut index = 1;
                let button_source = match values.get(index) {
                    Some(Value::Text(value)) => {
                        index += 1;
                        (!value.is_empty()).then_some(value.clone())
                    }
                    _ => None,
                };
                let mapping_source = match values.get(index) {
                    Some(Value::Text(value)) => {
                        index += 1;
                        (!value.is_empty()).then_some(value.clone())
                    }
                    _ => None,
                };
                let mut dimensions = [(0, false); 3];
                for (target, (value, pixels)) in dimensions
                    .iter_mut()
                    .zip(values[index..].iter().zip(&pixels[index..]))
                {
                    let Value::Int(value) = value else {
                        return Some(self.fault(
                            "E_PRINT_IMG_VALUE_TYPE",
                            "PRINT_IMG size and position arguments must be integers",
                            span,
                        ));
                    };
                    let Ok(value) = i32::try_from(*value) else {
                        return Some(self.fault(
                            "E_PRINT_IMG_VALUE_RANGE",
                            "PRINT_IMG size or position is outside the 32-bit range",
                            span,
                        ));
                    };
                    *target = (value, *pixels);
                }
                self.output.push(OutputOp::Alignment {
                    value: self.alignment.clone(),
                });
                self.output.push(OutputOp::Image {
                    source: source.to_string_lossy(),
                    button_source: button_source.map(|value| value.to_string_lossy()),
                    mapping_source: mapping_source.map(|value| value.to_string_lossy()),
                    width: dimensions[0].0,
                    width_px: dimensions[0].1,
                    height: dimensions[1].0,
                    height_px: dimensions[1].1,
                    y: dimensions[2].0,
                    y_px: dimensions[2].1,
                    alt: format!("<img src=\"{source}\">"),
                    value: None,
                });
                None
            }
            ExpressionContinuation::PrintShape { kind, pixels } => {
                if values.len() != pixels.len() {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "PRINT shape continuation has an invalid value layout",
                        span,
                    ));
                }
                let mut params = Vec::with_capacity(values.len());
                for (value, pixels) in values.iter().zip(pixels) {
                    let Value::Int(value) = value else {
                        return Some(self.fault(
                            "E_PRINT_SHAPE_VALUE_TYPE",
                            "PRINT shape arguments must be integers",
                            span,
                        ));
                    };
                    let Ok(value) = i32::try_from(*value) else {
                        return Some(self.fault(
                            "E_PRINT_SHAPE_VALUE_RANGE",
                            "PRINT shape argument is outside the 32-bit range",
                            span,
                        ));
                    };
                    params.push((value, pixels));
                }
                match (kind, params.as_slice()) {
                    (brera_core::PrintShape::Space, [(width, width_px)]) if *width >= 0 => {
                        self.output.push(OutputOp::Space {
                            width: *width,
                            width_px: *width_px,
                        });
                    }
                    (brera_core::PrintShape::Rectangle, [(width, width_px)]) if *width > 0 => {
                        self.output.push(OutputOp::Rectangle {
                            x: 0,
                            x_px: false,
                            y: 0,
                            y_px: false,
                            width: *width,
                            width_px: *width_px,
                            height: 100,
                            height_px: false,
                            color: self.foreground_color,
                            button_color: self.program.project_config.focus_color,
                            alt: format!("<shape type=\"rect\" param=\"{width}\">"),
                            value: None,
                        });
                    }
                    (
                        brera_core::PrintShape::Rectangle,
                        [(x, x_px), (y, y_px), (width, width_px), (height, height_px)],
                    ) if *x >= 0 && *width > 0 && *height > 0 => {
                        self.output.push(OutputOp::Rectangle {
                            x: *x,
                            x_px: *x_px,
                            y: *y,
                            y_px: *y_px,
                            width: *width,
                            width_px: *width_px,
                            height: *height,
                            height_px: *height_px,
                            color: self.foreground_color,
                            button_color: self.program.project_config.focus_color,
                            alt: format!(
                                "<shape type=\"rect\" param=\"{x},{y},{width},{height}\">"
                            ),
                            value: None,
                        });
                    }
                    _ => {
                        return Some(self.fault(
                            "E_PRINT_SHAPE_RANGE",
                            "PRINT shape dimensions are invalid",
                            span,
                        ));
                    }
                }
                None
            }
            ExpressionContinuation::PrintStatus { kind } => {
                let character = values.first().map(Value::as_int);
                self.finish_status_print(kind, character, span).err()
            }
            ExpressionContinuation::PrintData {
                expressions,
                next,
                newline,
                wait,
                kana,
                default_color,
            } => {
                if let Some(value) = values.into_iter().next() {
                    let restore_color = self.begin_default_color(default_color);
                    self.output.push(OutputOp::Text {
                        text: self.print_text(value.as_era_string(), kana),
                    });
                    if let Some(expression) = expressions.get(next).cloned() {
                        self.output.push(OutputOp::Newline);
                        self.end_default_color(restore_color);
                        return self.start_values_expression(
                            vec![expression],
                            ExpressionContinuation::PrintData {
                                expressions,
                                next: next + 1,
                                newline,
                                wait,
                                kana,
                                default_color,
                            },
                            span,
                        );
                    }
                    if newline {
                        self.output.push(OutputOp::Newline);
                    }
                    self.end_default_color(restore_color);
                } else if newline {
                    self.output.push(OutputOp::Newline);
                }
                if wait {
                    Some(
                        self.input
                            .suspend(InputWait::plain(InputKind::EnterKey, true)),
                    )
                } else {
                    None
                }
            }
            ExpressionContinuation::PrintDataTarget {
                variable,
                selected,
                expressions,
                newline,
                wait,
                kana,
                default_color,
            } => {
                let (variable, indices) =
                    match self.evaluate_target_indices(variable, &values, span) {
                        Ok(target) => target,
                        Err(event) => return Some(event),
                    };
                if let Err(event) = self.set_checked(variable, indices, Value::Int(selected), span)
                {
                    return Some(event);
                }
                self.start_print_data(expressions, newline, wait, kana, default_color, span)
            }
            ExpressionContinuation::LoopTest {
                mut targets,
                mut read,
                jump,
            } => {
                let target = targets.remove(0);
                let (variable, indices) =
                    match self.evaluate_target_indices(target.variable, &values, span) {
                        Ok(target) => target,
                        Err(event) => return Some(event),
                    };
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                read.push((variable, indices));
                if let Some(next) = targets.first() {
                    self.start_values_expression(
                        next.indices.clone(),
                        ExpressionContinuation::LoopTest {
                            targets,
                            read,
                            jump,
                        },
                        span,
                    )
                } else {
                    let [current, end, step] = read.as_slice() else {
                        return Some(self.fault(
                            "E_EXPR_STATE",
                            "invalid loop test continuation",
                            span,
                        ));
                    };
                    let current = match self.get_checked(current.0, &current.1, span) {
                        Ok(current) => current.as_int(),
                        Err(event) => return Some(event),
                    };
                    let end = self.get_resolved(end.0, &end.1).as_int();
                    let step = self.get_resolved(step.0, &step.1).as_int();
                    self.jump_if_loop_end(current, end, step, jump);
                    None
                }
            }
            ExpressionContinuation::StringData { target } => {
                let value = Value::String(
                    values
                        .into_iter()
                        .map(|value| value.as_string())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
                self.start_values_expression(
                    target.indices,
                    ExpressionContinuation::Assign {
                        variable: target.variable,
                        value,
                        add: false,
                    },
                    span,
                )
            }
            ExpressionContinuation::ReuseLine => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "REUSELASTLINE continuation requires one value",
                        span,
                    ));
                };
                self.output.push(OutputOp::Reuse {
                    text: value.as_era_string(),
                });
                None
            }
            ExpressionContinuation::SetFont => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SETFONT continuation requires one value",
                        span,
                    ));
                };
                let value = value.as_string();
                if value.is_empty() {
                    self.font_name
                        .clone_from(&self.program.project_config.font_name);
                    self.font_explicit = false;
                } else {
                    self.font_name = value;
                    self.font_explicit = true;
                }
                self.output.push(OutputOp::Font {
                    name: self.font_explicit.then(|| self.font_name.clone()),
                });
                None
            }
            ExpressionContinuation::FontStyle { add } => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "FONTSTYLE continuation requires one value",
                        span,
                    ));
                };
                let value = value.as_int() as u8 & 0x0f;
                self.font_style = if add { self.font_style | value } else { value };
                self.output.push(OutputOp::Style {
                    bits: i32::from(self.font_style),
                });
                None
            }
            ExpressionContinuation::ForceKana => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "FORCEKANA continuation requires one value",
                        span,
                    ));
                };
                let mode = value.as_int();
                if (0..=3).contains(&mode) {
                    self.kana_mode = mode as u8;
                    None
                } else {
                    Some(self.fault(
                        "E_FORCEKANA_RANGE",
                        "FORCEKANA mode must be between 0 and 3",
                        span,
                    ))
                }
            }
            ExpressionContinuation::DataTableColumnOptions => {
                let [table_name, column_name, defaults @ ..] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "DT_COLUMN_OPTIONS continuation requires a table, column, and default",
                        span,
                    ));
                };
                let table_name = table_name.as_era_string();
                let column_name = column_name.as_era_string();
                if self.data.data_tables.get(&table_name).is_some_and(|table| {
                    column_name
                        .as_str()
                        .is_some_and(|name| table.column_lookup_uses_collation(name))
                }) {
                    self.record_approximation("DT_COLUMN_OPTIONS", "icu-root-collation", span);
                }
                let allocation_limit = self.data_table_allocation_limit(&table_name, None);
                let Some(table) = self.data_table_for_generation(&table_name, None) else {
                    self.set_named_internal("RESULT", Value::Int(-1));
                    return None;
                };
                if table.column_index_era(&column_name).is_none() {
                    self.set_named_internal("RESULT", Value::Int(0));
                    return None;
                };
                for value in defaults {
                    let value = match value {
                        Value::Int(value) => DataValue::Int(*value),
                        Value::Text(value) => DataValue::String(value.clone()),
                        Value::Empty => {
                            return Some(self.fault(
                                "E_DT_VALUE_TYPE",
                                "DT_COLUMN_OPTIONS does not accept an empty default value",
                                span,
                            ));
                        }
                    };
                    let result = self
                        .data_table_for_generation_mut(&table_name, None)
                        .expect("table existence checked")
                        .set_column_default_era_with_limit(&column_name, &value, allocation_limit);
                    if let Err(error) = result {
                        return Some(self.data_table_fault("DT_COLUMN_OPTIONS", error, span));
                    }
                }
                None
            }
            ExpressionContinuation::Input {
                string,
                one,
                buttons_only,
            } => {
                let kind = if string {
                    InputKind::String
                } else {
                    InputKind::Integer
                };
                let default_value = values.first().map(|value| {
                    if string {
                        Value::String(value.as_era_string())
                    } else {
                        Value::Int(value.as_int())
                    }
                });
                let mouse_input = values.get(1).is_some_and(|value| value.as_int() != 0);
                if self.message_skip && values.get(2).is_some() {
                    let Some(value) = default_value else {
                        return Some(self.fault(
                            "E_INPUT_SKIP_DEFAULT",
                            "skippable input requires a default value",
                            span,
                        ));
                    };
                    self.store_skipped_input_result(kind, value, mouse_input);
                    self.is_timeout = false;
                    return None;
                }
                let allowed_values = buttons_only.then(|| {
                    self.output
                        .visible_buttons()
                        .iter()
                        .filter_map(|value| match (string, value) {
                            (false, Value::Int(value)) => Some(Value::Int(*value)),
                            (true, Value::Int(value)) => Some(Value::String(value.to_string())),
                            (true, Value::Text(value)) => Some(Value::Text(value.clone())),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                });
                if allowed_values.as_ref().is_some_and(Vec::is_empty) {
                    self.output.clear_button_generation();
                    if let Some(value) = default_value {
                        self.store_input_result(kind, value);
                        self.is_timeout = false;
                        None
                    } else {
                        Some(self.fault(
                            "E_BINPUT_BUTTON",
                            "button-only input requires a current-generation button or default value",
                            span,
                        ))
                    }
                } else {
                    Some(self.suspend_input(InputWait {
                        kind,
                        one,
                        generation: 0,
                        input_site: None,
                        timeout_ms: None,
                        default_value,
                        display_time_remain: false,
                        timeout_message: None,
                        animation_interval_ms: None,
                        can_click: mouse_input,
                        accept_buttons: true,
                        accept_input: true,
                        stop_message_skip: false,
                        allowed_values,
                    }))
                }
            }
            ExpressionContinuation::TimedInput { string, one } => {
                let [timeout, default_value, rest @ ..] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "timed input continuation requires at least two values",
                        span,
                    ));
                };
                let timeout = timeout.as_int();
                if !(0..=u32::MAX as i64).contains(&timeout) {
                    return Some(self.fault(
                        "E_TINPUT_RANGE",
                        "timed input timeout must fit an unsigned 32-bit integer",
                        span,
                    ));
                }
                let kind = if string {
                    InputKind::String
                } else {
                    InputKind::Integer
                };
                let default_value = if string {
                    Value::String(default_value.as_era_string())
                } else {
                    Value::Int(default_value.as_int())
                };
                let mouse_input = rest.get(2).is_some_and(|value| value.as_int() == 1);
                if self.message_skip && rest.get(3).is_some() {
                    self.store_skipped_input_result(kind, default_value, mouse_input);
                    self.is_timeout = false;
                    return None;
                }
                let timeout_message = rest
                    .get(1)
                    .map(Value::as_string)
                    .unwrap_or_else(|| self.program.project_config.timeup_label.clone());
                Some(self.suspend_input(InputWait {
                    kind,
                    one,
                    generation: 0,
                    input_site: None,
                    timeout_ms: (timeout > 0).then_some(timeout as u32),
                    default_value: Some(default_value),
                    display_time_remain: rest.first().is_none_or(|value| value.as_int() != 0),
                    timeout_message: (!timeout_message.is_empty()).then_some(timeout_message),
                    animation_interval_ms: None,
                    can_click: mouse_input,
                    accept_buttons: true,
                    accept_input: true,
                    stop_message_skip: false,
                    allowed_values: None,
                }))
            }
            ExpressionContinuation::TimedWait => {
                let [timeout, force] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "TWAIT continuation requires two values",
                        span,
                    ));
                };
                let timeout = timeout.as_int();
                if !(0..=u32::MAX as i64).contains(&timeout) {
                    return Some(self.fault(
                        "E_TWAIT_RANGE",
                        "TWAIT timeout must fit an unsigned 32-bit integer",
                        span,
                    ));
                }
                let force = force.as_int() != 0;
                if self.message_skip && !force {
                    return None;
                }
                self.clear_train_event_com_end_wait();
                Some(self.suspend_input(InputWait {
                    kind: InputKind::EnterKey,
                    one: true,
                    generation: 0,
                    input_site: None,
                    timeout_ms: (timeout > 0).then_some(timeout as u32),
                    default_value: None,
                    display_time_remain: false,
                    timeout_message: None,
                    animation_interval_ms: None,
                    can_click: !force,
                    accept_buttons: false,
                    accept_input: !force,
                    stop_message_skip: force,
                    allowed_values: None,
                }))
            }
            ExpressionContinuation::PrimitiveInput => {
                let [timeout] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "primitive input continuation requires one timeout value",
                        span,
                    ));
                };
                let timeout = timeout.as_int();
                let timeout_ms = if timeout <= 0 {
                    None
                } else if timeout <= i32::MAX as i64 {
                    Some(timeout as u32)
                } else {
                    return Some(self.fault(
                        "E_INPUTMOUSEKEY_TIMEOUT",
                        "INPUTMOUSEKEY timeout exceeds the browser timer range",
                        span,
                    ));
                };
                Some(self.suspend_input(InputWait {
                    kind: InputKind::PrimitiveMouseKey,
                    one: false,
                    generation: 0,
                    input_site: None,
                    timeout_ms,
                    default_value: None,
                    display_time_remain: false,
                    timeout_message: None,
                    animation_interval_ms: None,
                    can_click: false,
                    accept_buttons: false,
                    accept_input: false,
                    stop_message_skip: true,
                    allowed_values: None,
                }))
            }
            ExpressionContinuation::ReturnForm { return_depth } => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "RETURNFORM continuation requires one value",
                        span,
                    ));
                };
                let source = brera_core::__internal::dynamic_source(value);
                let mut parts = split_arguments(&source);
                if parts.len() > 1
                    && parts.last().is_some_and(|part| part.is_empty())
                    && parts[..parts.len() - 1].iter().all(|part| !part.is_empty())
                {
                    parts.pop();
                }
                let expressions = if parts.len() == 1 && parts[0].is_empty() {
                    vec![vec![ExprOp::Int(0)].into()]
                } else {
                    let mut expressions = Vec::with_capacity(parts.len());
                    for part in parts {
                        match self.compile_dynamic_integer_expression(part, span) {
                            Ok(expression) => expressions.push(expression),
                            Err(fault) => return Some(VmEvent::Fault { fault }),
                        }
                    }
                    expressions
                };
                let first = expressions[0].clone();
                let machine = self.expression_machine(first, span, false);
                self.continue_expression(PendingExpression::Return {
                    machine,
                    expressions: expressions.into(),
                    next: 1,
                    values: Vec::new(),
                    function_value: false,
                    return_depth,
                    span,
                })
            }
            ExpressionContinuation::ClearLine => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "CLEARLINE continuation requires one value",
                        span,
                    ));
                };
                let lines = value.as_int() as i32;
                if lines > 0 {
                    self.output.push(OutputOp::Clear {
                        lines: lines as u32,
                    });
                }
                None
            }
            ExpressionContinuation::Redraw => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "REDRAW continuation requires one value",
                        span,
                    ));
                };
                self.output.push(OutputOp::Redraw {
                    mode: value.as_int() as i32,
                });
                None
            }
            ExpressionContinuation::SetColor { background } => {
                let values = values.iter().map(Value::as_int).collect::<Vec<_>>();
                let rgb = match values.as_slice() {
                    [rgb] => (*rgb & 0x00ff_ffff) as u32,
                    [red, green, blue] if values.iter().all(|value| (0..=255).contains(value)) => {
                        ((red << 16) | (green << 8) | blue) as u32
                    }
                    _ => {
                        return Some(self.fault(
                            "E_COLOR_RANGE",
                            "color components must be in 0..=255",
                            span,
                        ));
                    }
                };
                if background {
                    self.background_color = rgb;
                    self.output.push(OutputOp::SurfaceBackground { rgb });
                } else {
                    self.foreground_color = rgb;
                    self.output.push(OutputOp::Color { rgb: Some(rgb) });
                }
                None
            }
            ExpressionContinuation::ResetStain => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "RESETSTAIN continuation requires one value",
                        span,
                    ));
                };
                self.reset_stain(value.as_int(), span).err()
            }
            ExpressionContinuation::DrawLine => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "DRAWLINE continuation requires one value",
                        span,
                    ));
                };
                let pattern = value.as_string();
                if pattern.is_empty() {
                    return Some(self.fault(
                        "E_DRAWLINE_EMPTY",
                        "DRAWLINE pattern must not be empty",
                        span,
                    ));
                }
                self.output.push(OutputOp::Rule {
                    pattern: Some(pattern),
                });
                None
            }
            ExpressionContinuation::Tooltip { command } => {
                let expected = if command == TooltipCommand::SetColor {
                    2
                } else {
                    1
                };
                if values.len() != expected {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "tooltip continuation has an invalid value count",
                        span,
                    ));
                }
                match command {
                    TooltipCommand::Custom => self.tooltip.custom = values[0].as_int() != 0,
                    TooltipCommand::Format => {
                        self.record_approximation("TOOLTIP_FORMAT", "css-tooltip-layout", span);
                        self.tooltip.format = values[0].as_int() as i32;
                    }
                    TooltipCommand::Image => self.tooltip.image = values[0].as_int() != 0,
                    TooltipCommand::SetColor => {
                        let foreground = values[0].as_int();
                        let background = values[1].as_int();
                        if !(0..=0xff_ffff).contains(&foreground)
                            || !(0..=0xff_ffff).contains(&background)
                        {
                            return Some(self.fault(
                                "E_TOOLTIP_COLOR",
                                "TOOLTIP_SETCOLOR requires colors from 0 to 0xFFFFFF",
                                span,
                            ));
                        }
                        self.tooltip.foreground = foreground as u32;
                        self.tooltip.background = background as u32;
                    }
                    TooltipCommand::SetDelay => {
                        let delay = values[0].as_int();
                        if !(0..=i32::MAX as i64).contains(&delay) {
                            return Some(self.fault(
                                "E_TOOLTIP_DELAY",
                                "TOOLTIP_SETDELAY requires a value from 0 to 2147483647",
                                span,
                            ));
                        }
                        self.tooltip.delay = delay as u32;
                    }
                    TooltipCommand::SetDuration => {
                        let duration = values[0].as_int();
                        if !(0..=i32::MAX as i64).contains(&duration) {
                            return Some(self.fault(
                                "E_TOOLTIP_DURATION",
                                "TOOLTIP_SETDURATION requires a value from 0 to 2147483647",
                                span,
                            ));
                        }
                        self.tooltip.duration = duration.min(i16::MAX as i64) as u32;
                    }
                    TooltipCommand::SetFont => self.tooltip.font = values[0].as_string(),
                    TooltipCommand::SetFontSize => {
                        self.record_approximation(
                            "TOOLTIP_SETFONTSIZE",
                            "css-tooltip-layout",
                            span,
                        );
                        self.tooltip.font_size = values[0].as_int();
                    }
                }
                None
            }
            ExpressionContinuation::Throw => console::finish_throw(self, values, span),
            ExpressionContinuation::Assert => console::finish_assert(self, values, span),
            ExpressionContinuation::SkipDisplay => console::finish_skip_display(self, values, span),
            ExpressionContinuation::MessageSkip => console::finish_message_skip(self, values, span),
            ExpressionContinuation::Await => {
                let milliseconds = values.first().map_or(0, Value::as_int);
                if !(0..=10_000).contains(&milliseconds) {
                    Some(self.fault(
                        "E_AWAIT_RANGE",
                        "AWAIT duration must be between 0 and 10000 ms",
                        span,
                    ))
                } else if milliseconds == 0 {
                    Some(VmEvent::Yield)
                } else {
                    match self.suspend_host(HostRequest::Timer {
                        milliseconds: milliseconds as u32,
                    }) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    }
                }
            }
            ExpressionContinuation::Audio {
                command,
                has_path,
                has_value,
            } => {
                let mut values = values.into_iter();
                let path = has_path.then(|| values.next().unwrap_or_default().as_string());
                let value = has_value.then(|| values.next().unwrap_or_default().as_int());
                match self.suspend_host_with(
                    HostRequest::Audio {
                        command,
                        path,
                        value,
                    },
                    HostContinuation::Audio,
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::Graphics { command, matrix } => {
                let mut values = values;
                if let Some((matrix, index_count)) = matrix {
                    if index_count > values.len() {
                        return Some(self.fault(
                            "E_EXPR_STATE",
                            "GDRAWG matrix continuation has invalid indices",
                            span,
                        ));
                    }
                    let index_values = values.split_off(values.len() - index_count);
                    let indices = match self.resolve_value_indices(matrix, &index_values, span) {
                        Ok(indices) => indices,
                        Err(event) => return Some(event),
                    };
                    let (error, name) = match command {
                        GraphicsCommand::DrawSprite => {
                            ("E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE")
                        }
                        _ => ("E_GDRAWG_COLOR_MATRIX", "GDRAWG"),
                    };
                    match self.color_matrix_values(matrix, indices, error, name, span) {
                        Ok(matrix) => values.extend(matrix),
                        Err(event) => return Some(event),
                    }
                }
                let arguments = self.graphics_host_arguments(command, values);
                match self.suspend_host(HostRequest::Graphics {
                    command,
                    arguments,
                    sprite_identity: None,
                    selected_sprite_identity: None,
                    retained_sprites: None,
                }) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::GraphicsStatementDone => None,
            ExpressionContinuation::CallTrain => {
                let Some(count) = values.first().map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "CALLTRAIN continuation requires one value",
                        span,
                    ));
                };
                if count < 0 {
                    return Some(self.fault(
                        "E_CALLTRAIN_COUNT",
                        "CALLTRAIN count cannot be negative",
                        span,
                    ));
                }
                let Some(variable) = self.variable_ids.get("SELECTCOM").copied() else {
                    return Some(self.fault(
                        "E_CALLTRAIN_SELECTCOM",
                        "CALLTRAIN requires the SELECTCOM array",
                        span,
                    ));
                };
                let Some(length) = self
                    .program
                    .variable_layouts
                    .get(variable as usize)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
                else {
                    return Some(self.fault(
                        "E_CALLTRAIN_SELECTCOM",
                        "SELECTCOM must be a one-dimensional integer array",
                        span,
                    ));
                };
                if count >= i64::from(length) {
                    return Some(self.fault(
                        "E_CALLTRAIN_RANGE",
                        "CALLTRAIN count must be smaller than the SELECTCOM length",
                        span,
                    ));
                }
                self.train_control.commands = (1..=count)
                    .map(|index| self.get(variable, &[index]).as_int())
                    .collect();
                self.train_control.next = 0;
                self.train_control.active = true;
                None
            }
            ExpressionContinuation::DoTrain => {
                let Some(command) = values.first().map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "DOTRAIN continuation requires one value",
                        span,
                    ));
                };
                self.force_train_command(command, span).err()
            }
            ExpressionContinuation::SaveDataSlot { description } => {
                let Some(slot) = values.first().map(Value::as_int) else {
                    return Some(self.fault("E_EXPR_STATE", "SAVEDATA requires a slot", span));
                };
                if !(0..=i64::from(i32::MAX)).contains(&slot) {
                    return Some(self.fault(
                        "E_SAVEDATA_SLOT",
                        "SAVEDATA slot must be in 0..2147483647",
                        span,
                    ));
                }
                self.start_values_expression(
                    vec![description],
                    ExpressionContinuation::SaveDataDescription { slot },
                    span,
                )
            }
            ExpressionContinuation::SaveDataDescription { slot } => {
                let Some(description) = values.into_iter().next() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SAVEDATA requires a description",
                        span,
                    ));
                };
                let description = description.as_string();
                if description.contains('\n') {
                    return Some(self.fault(
                        "E_SAVEDATA_DESCRIPTION",
                        "SAVEDATA description cannot contain a newline",
                        span,
                    ));
                }
                let path = self.save_file_path(&format!("save{slot:02}.sav"));
                let document = match self.save_document(description) {
                    Ok(document) => std::sync::Arc::new(document),
                    Err(error) => {
                        self.output.push(OutputOp::Text {
                            text: format!("[error] SAVEDATA failed: {error}").into(),
                        });
                        self.output.push(OutputOp::Newline);
                        return None;
                    }
                };
                match self.suspend_host_with(
                    HostRequest::WriteSaveData {
                        path,
                        document,
                        binary: self.program.project_config.system_save_in_binary,
                        compressed: self.binary_save_compressed(),
                        utf8: self.text_save_uses_utf8(),
                    },
                    HostContinuation::SaveData,
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::DeleteData => {
                let Some(slot) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "DELDATA continuation requires one value",
                        span,
                    ));
                };
                let slot = slot.as_int();
                if !(0..=i64::from(i32::MAX)).contains(&slot) {
                    return Some(self.fault(
                        "E_DELDATA_SLOT",
                        "DELDATA slot must be in 0..2147483647",
                        span,
                    ));
                }
                match self.suspend_host_with(
                    HostRequest::DeleteFile {
                        path: self.save_file_path(&format!("save{slot:02}.sav")),
                    },
                    HostContinuation::DeleteData,
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::LoadData => {
                let Some(slot) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "LOADDATA continuation requires one value",
                        span,
                    ));
                };
                let slot = slot.as_int();
                if !(0..=i64::from(i32::MAX)).contains(&slot) {
                    return Some(self.fault(
                        "E_LOADDATA_SLOT",
                        "LOADDATA slot must be in 0..2147483647",
                        span,
                    ));
                }
                match self.suspend_host_with(
                    HostRequest::ReadSaveData {
                        path: self.save_file_path(&format!("save{slot:02}.sav")),
                    },
                    HostContinuation::LoadData { slot },
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::LoadChara => {
                let Some(name) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "LOADCHARA continuation requires one value",
                        span,
                    ));
                };
                match self.suspend_host_with(
                    HostRequest::ReadDataFile {
                        path: format!("dat/chara_{}.dat", name.as_string()),
                        file_type: 3,
                    },
                    HostContinuation::LoadChara,
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            ExpressionContinuation::SaveCharaStage {
                expressions,
                next,
                values: mut collected,
                mut character_count,
                mut seen,
            } => {
                let Some(value) = values.into_iter().next() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SAVECHARA requires an argument",
                        span,
                    ));
                };
                if collected.len() == 1 {
                    character_count = Some(self.data.character_count);
                } else if collected.len() >= 2 {
                    let slot = value.as_int();
                    if u32::try_from(slot)
                        .ok()
                        .is_none_or(|slot| character_count.is_none_or(|count| slot >= count))
                    {
                        return Some(self.fault(
                            "E_CHARACTER_RANGE",
                            &format!("character slot {slot} is out of range"),
                            span,
                        ));
                    }
                    if !seen.insert(slot as u32) {
                        return Some(self.fault(
                            "E_SAVECHARA_DUPLICATE",
                            "SAVECHARA character slots must be unique",
                            span,
                        ));
                    }
                }
                collected.push(value);
                if let Some(expression) = expressions.get(next).cloned() {
                    return self.start_values_expression(
                        vec![expression],
                        ExpressionContinuation::SaveCharaStage {
                            expressions,
                            next: next + 1,
                            values: collected,
                            character_count,
                            seen,
                        },
                        span,
                    );
                }
                let [name, description, characters @ ..] = collected.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SAVECHARA requires a name and description",
                        span,
                    ));
                };
                let slots = characters
                    .iter()
                    .map(|value| value.as_int() as u32)
                    .collect();
                self.finish_save_chara(name.as_string(), description.as_string(), slots, span)
            }
            ExpressionContinuation::StringLength { unicode } => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "string length continuation requires one value",
                        span,
                    ));
                };
                let value = value.as_era_string();
                let length = if unicode {
                    value.utf16_len() as i64
                } else {
                    encoded_length(&value, self.program.project_config.east_asian_language)
                };
                self.set_return_results(vec![Value::Int(length)]);
                None
            }
            ExpressionContinuation::EncodeUnicode => {
                let Some(value) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ENCODETOUNI continuation requires one value",
                        span,
                    ));
                };
                self.encode_unicode_era_string(&value.as_era_string(), span)
                    .err()
            }
            ExpressionContinuation::Randomize => {
                let Some(seed) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "RANDOMIZE continuation requires one value",
                        span,
                    ));
                };
                self.data.rng.seed(seed.as_int());
                None
            }
            ExpressionContinuation::Assign {
                variable,
                value,
                add,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let value = if add {
                    Value::Int(
                        self.get_resolved(variable, &indices)
                            .as_int()
                            .wrapping_add(value.as_int()),
                    )
                } else {
                    value
                };
                self.set_checked_resolved(variable, indices, value, span)
                    .err()
            }
            ExpressionContinuation::UpdateTarget {
                variable,
                indices,
                operation,
            } => {
                let Some(value) = values.first().cloned() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "compound assignment continuation requires one value",
                        span,
                    ));
                };
                self.start_values_expression(
                    indices,
                    ExpressionContinuation::UpdateApply {
                        variable,
                        value,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::UpdateTargetFirst {
                variable,
                target,
                value,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let current = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::UpdateReadRhs {
                        variable,
                        target,
                        current,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::UpdateRhsFirst {
                variable,
                target,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let Some(right) = values.first().cloned() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "compound assignment continuation requires one value",
                        span,
                    ));
                };
                if matches!(operation, BinaryOp::Div | BinaryOp::Rem)
                    && let Err(event) = self.binary(operation, Value::Int(0), right.clone(), span)
                {
                    return Some(event);
                }
                let write_target = target.clone();
                self.start_values_expression(
                    target,
                    ExpressionContinuation::UpdateReadWrite {
                        variable,
                        target: write_target,
                        right,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::UpdateReadRhs {
                variable,
                target,
                current,
                operation,
            } => {
                let Some(right) = values.first().cloned() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "compound assignment continuation requires one value",
                        span,
                    ));
                };
                let value = match self.binary(operation, current, right, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                self.start_values_expression(
                    target,
                    ExpressionContinuation::UpdateWrite { variable, value },
                    span,
                )
            }
            ExpressionContinuation::UpdateReadWrite {
                variable,
                target,
                right,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let current = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                let value = match self.binary(operation, current, right, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                self.start_values_expression(
                    target,
                    ExpressionContinuation::UpdateWrite { variable, value },
                    span,
                )
            }
            ExpressionContinuation::UpdateWrite { variable, value } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                self.set_checked(variable, indices, value, span).err()
            }
            ExpressionContinuation::UpdateApply {
                variable,
                value,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let current = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                let value = match self.binary(operation, current, value, span) {
                    Ok(value) => value,
                    Err(event) => return Some(event),
                };
                self.set_checked(variable, indices, value, span).err()
            }
            ExpressionContinuation::BeginUpdate {
                variable,
                value,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                self.start_update_expression(value, variable, indices, operation, span)
            }
            ExpressionContinuation::Times {
                variable,
                index_count,
                denominator,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let Some(numerator) = values.get(index_count).map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "TIMES continuation is missing its numerator",
                        span,
                    ));
                };
                let mut indices = Vec::with_capacity(index_count);
                for (dimension, index) in values[..index_count].iter().cloned().enumerate() {
                    match self.variable_index(variable, dimension, index_count, index, span) {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let current = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value.as_int(),
                    Err(event) => return Some(event),
                };
                let value = if self
                    .program
                    .project_config
                    .runtime_flag("TimesNotRigorousCalculation")
                {
                    (current as f64 * (numerator as f64 / denominator as f64)) as i64
                } else {
                    let value =
                        i128::from(current) * i128::from(numerator) / i128::from(denominator);
                    i64::try_from(value).unwrap_or(i64::MIN)
                };
                self.set_checked_resolved(variable, indices, Value::Int(value), span)
                    .err()
            }
            ExpressionContinuation::TimesTarget {
                variable,
                target,
                numerator,
                denominator,
                static_factor,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let mut indices = Vec::with_capacity(values.len());
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, target.len(), index, span) {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                if let Some(factor) = static_factor {
                    let current = match self.get_checked(variable, &indices, span) {
                        Ok(value) => value.as_int(),
                        Err(event) => return Some(event),
                    };
                    let value = match self.times_static_value(current, factor, span) {
                        Ok(value) => value,
                        Err(event) => return Some(event),
                    };
                    self.start_values_expression(
                        target,
                        ExpressionContinuation::TimesWrite {
                            variable,
                            value: Value::Int(value),
                        },
                        span,
                    )
                } else {
                    self.start_values_expression(
                        vec![numerator],
                        ExpressionContinuation::TimesRead {
                            variable,
                            target,
                            indices,
                            denominator,
                            static_factor: None,
                        },
                        span,
                    )
                }
            }
            ExpressionContinuation::TimesRead {
                variable,
                target,
                indices,
                denominator,
                static_factor,
            } => {
                let Some(numerator) = values.first().map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "TIMES continuation is missing its numerator",
                        span,
                    ));
                };
                let current = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value.as_int(),
                    Err(event) => return Some(event),
                };
                let value = if let Some(factor) = static_factor {
                    match self.times_static_value(current, factor, span) {
                        Ok(value) => value,
                        Err(event) => return Some(event),
                    }
                } else if self
                    .program
                    .project_config
                    .runtime_flag("TimesNotRigorousCalculation")
                {
                    (current as f64 * (numerator as f64 / denominator as f64)) as i64
                } else {
                    let value =
                        i128::from(current) * i128::from(numerator) / i128::from(denominator);
                    i64::try_from(value).unwrap_or(i64::MIN)
                };
                self.start_values_expression(
                    target,
                    ExpressionContinuation::TimesWrite {
                        variable,
                        value: Value::Int(value),
                    },
                    span,
                )
            }
            ExpressionContinuation::TimesWrite { variable, value } => {
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                self.set_checked_resolved(variable, indices, value, span)
                    .err()
            }
            ExpressionContinuation::BitUpdateExpression {
                variable,
                target,
                bits,
                next,
                operation,
            } => {
                let Some(bit) = values.first().map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "bit update continuation requires one bit index",
                        span,
                    ));
                };
                if !(0..64).contains(&bit) {
                    return Some(self.fault("E_BIT_RANGE", "bit index must be in 0..64", span));
                }
                self.start_values_expression(
                    target.clone(),
                    ExpressionContinuation::BitUpdateRead {
                        variable,
                        target,
                        bit,
                        bits,
                        next,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::BitUpdateRead {
                variable,
                target,
                bit,
                bits,
                next,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let mask = 1_i64.wrapping_shl(bit as u32);
                let mut value = match self.get_checked(variable, &indices, span) {
                    Ok(value) => value.as_int(),
                    Err(event) => return Some(event),
                };
                match operation {
                    BitOperation::Set => value |= mask,
                    BitOperation::Clear => value &= !mask,
                    BitOperation::Invert => value ^= mask,
                }
                self.start_values_expression(
                    target.clone(),
                    ExpressionContinuation::BitUpdateWrite {
                        variable,
                        target,
                        value: Value::Int(value),
                        bits,
                        next,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::BitUpdateWrite {
                variable,
                target,
                value,
                bits,
                next,
                operation,
            } => {
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                if let Err(event) = self.set_checked(variable, indices, value, span) {
                    return Some(event);
                }
                let bit = bits.get(next).cloned()?;
                self.start_values_expression(
                    vec![bit],
                    ExpressionContinuation::BitUpdateExpression {
                        variable,
                        target,
                        bits,
                        next: next + 1,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::BitUpdateTarget {
                variable,
                bits,
                operation,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = match self.normalize_variable_indices(variable, &indices, span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                let bit = bits.first().cloned()?;
                self.start_values_expression(
                    vec![bit],
                    ExpressionContinuation::BitUpdateBit {
                        variable,
                        indices,
                        bits,
                        next: 1,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::BitUpdateBit {
                variable,
                indices,
                bits,
                next,
                operation,
            } => {
                let Some(bit) = values.first().map(Value::as_int) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "bit update continuation requires one bit index",
                        span,
                    ));
                };
                if !(0..64).contains(&bit) {
                    return Some(self.fault("E_BIT_RANGE", "bit index must be in 0..64", span));
                }
                let mask = 1_i64.wrapping_shl(bit as u32);
                let mut value = self.get(variable, &indices).as_int();
                match operation {
                    BitOperation::Set => value |= mask,
                    BitOperation::Clear => value &= !mask,
                    BitOperation::Invert => value ^= mask,
                }
                if let Err(event) =
                    self.set_checked(variable, indices.clone(), Value::Int(value), span)
                {
                    return Some(event);
                }
                let bit = bits.get(next).cloned()?;
                self.start_values_expression(
                    vec![bit],
                    ExpressionContinuation::BitUpdateBit {
                        variable,
                        indices,
                        bits,
                        next: next + 1,
                        operation,
                    },
                    span,
                )
            }
            ExpressionContinuation::SwapLeft {
                left_variable,
                right,
            } => {
                let right = match self.capture_target(right, span) {
                    Ok(target) => target,
                    Err(event) => return Some(event),
                };
                self.start_values_expression(
                    right.indices,
                    ExpressionContinuation::SwapRight {
                        left_variable,
                        left_values: values,
                        right_variable: right.variable,
                    },
                    span,
                )
            }
            ExpressionContinuation::SwapRight {
                left_variable,
                mut left_values,
                right_variable,
            } => {
                let left_index_count = left_values.len();
                left_values.extend(values);
                self.finish_values_expression(
                    left_values,
                    ExpressionContinuation::Swap {
                        left_variable,
                        left_index_count,
                        right_variable,
                    },
                    span,
                )
            }
            ExpressionContinuation::Swap {
                left_variable,
                left_index_count,
                right_variable,
            } => {
                if values.len() < left_index_count {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SWAP continuation has missing target indices",
                        span,
                    ));
                }
                let (left_indices, right_indices) = values.split_at(left_index_count);
                let left_variable = match self.resolve_reference_checked(left_variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let right_variable = match self.resolve_reference_checked(right_variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let left_indices =
                    match self.resolve_target_indices(left_variable, left_indices, span) {
                        Ok(indices) => indices,
                        Err(event) => return Some(event),
                    };
                let right_indices =
                    match self.resolve_target_indices(right_variable, right_indices, span) {
                        Ok(indices) => indices,
                        Err(event) => return Some(event),
                    };
                let Some(left_layout) = self.resolved_layout(left_variable) else {
                    return Some(self.fault("E_VARIABLE_ID", "invalid SWAP target", span));
                };
                let Some(right_layout) = self.resolved_layout(right_variable) else {
                    return Some(self.fault("E_VARIABLE_ID", "invalid SWAP target", span));
                };
                if left_layout.value_type != right_layout.value_type {
                    return Some(self.fault(
                        "E_SWAP_TYPE",
                        "SWAP targets must have the same value type",
                        span,
                    ));
                }
                if let Err(event) = self.checked_write_indices(left_variable, &left_indices, span) {
                    return Some(event);
                }
                if let Err(event) = self.checked_write_indices(right_variable, &right_indices, span)
                {
                    return Some(event);
                }
                let left_value = self.get(left_variable, &left_indices).clone();
                let right_value = self.get(right_variable, &right_indices).clone();
                if let Err(event) = self.set_checked(left_variable, left_indices, right_value, span)
                {
                    return Some(event);
                }
                self.set_checked(right_variable, right_indices, left_value, span)
                    .err()
            }
            ExpressionContinuation::ArrayCopy => collections::finish_array_copy(self, values, span),
            ExpressionContinuation::ArrayRemove {
                variable,
                index_count,
            } => {
                if values.len() != index_count + 2 {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYREMOVE continuation has an invalid value count",
                        span,
                    ));
                }
                let target = match self.resolve_mutable_array_slice_target(
                    variable,
                    &values[..index_count],
                    "ARRAYREMOVE",
                    span,
                ) {
                    Ok(target) => target,
                    Err(event) => return Some(event),
                };
                let start = active_int32(values[index_count].as_int());
                let string = self
                    .resolved_layout(target.variable)
                    .is_some_and(|layout| layout.value_type == ValueType::String);
                let Some(start) = usize::try_from(start)
                    .ok()
                    .filter(|start| *start < target.length || string && *start == target.length)
                else {
                    return Some(self.fault(
                        "E_ARRAY_RANGE",
                        "ARRAYREMOVE start is out of range",
                        span,
                    ));
                };
                let count = active_int32(values[index_count + 1].as_int());
                let count = if count <= 0 {
                    target.length - start
                } else {
                    usize::try_from(count)
                        .unwrap_or(usize::MAX)
                        .min(target.length - start)
                };
                if count != 0 {
                    let layout_variable = self.reference_storage_layout(target.variable);
                    let fill = self
                        .program
                        .variable_layouts
                        .get(layout_variable as usize)
                        .map_or(Value::Empty, default_value);
                    if target.prefix.is_empty()
                        && !self.is_reference_storage_bound(target.variable)
                        && let Some(Some(values)) =
                            self.data.dense_variables.get_mut(target.variable as usize)
                    {
                        values[start..].rotate_left(count);
                        let fill_start = values.len() - count;
                        values[fill_start..].fill(fill);
                        self.mark_dense_dirty(target.variable);
                    } else {
                        let mut values = self.read_array_range(&target, start, target.length);
                        values.rotate_left(count);
                        let fill_start = values.len() - count;
                        values[fill_start..].fill(fill);
                        self.write_array_range(&target, start, values);
                    }
                }
                None
            }
            ExpressionContinuation::ArraySortStart {
                variable,
                index_count,
                descending,
                has_start,
                count,
            } => {
                if values.len() != index_count + usize::from(has_start) {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSORT continuation has an invalid value count",
                        span,
                    ));
                }
                if has_start && active_int32(values[index_count].as_int()) < 0 {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSORT start is negative", span));
                }
                if let Some(count) = count {
                    self.start_values_expression(
                        vec![count],
                        ExpressionContinuation::ArraySortCount {
                            variable,
                            index_count,
                            descending,
                            has_start,
                            preceding: values,
                        },
                        span,
                    )
                } else {
                    self.finish_values_expression(
                        values,
                        ExpressionContinuation::ArraySort {
                            variable,
                            index_count,
                            descending,
                            has_start,
                            has_count: false,
                        },
                        span,
                    )
                }
            }
            ExpressionContinuation::ArraySortCount {
                variable,
                index_count,
                descending,
                has_start,
                mut preceding,
            } => {
                preceding.extend(values);
                self.finish_values_expression(
                    preceding,
                    ExpressionContinuation::ArraySort {
                        variable,
                        index_count,
                        descending,
                        has_start,
                        has_count: true,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArraySort {
                variable,
                index_count,
                descending,
                has_start,
                has_count,
            } => {
                let expected = index_count + usize::from(has_start) + usize::from(has_count);
                if values.len() != expected {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSORT continuation has an invalid value count",
                        span,
                    ));
                }
                let mut next = index_count;
                let start = if has_start {
                    let value = active_int32(values[next].as_int());
                    next += 1;
                    value
                } else {
                    0
                };
                let count = has_count.then(|| active_int32(values[next].as_int()));
                if start < 0 {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSORT start is negative", span));
                }
                if count.is_some_and(|count| count < 0) {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSORT count is negative", span));
                }
                if count == Some(0) {
                    return None;
                }
                let target = match self.resolve_mutable_array_slice_target(
                    variable,
                    &values[..index_count],
                    "ARRAYSORT",
                    span,
                ) {
                    Ok(target) => target,
                    Err(event) => return Some(event),
                };
                let Some((start, end)) = checked_array_range(start, count, target.length) else {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSORT range is invalid", span));
                };
                if self.program.variable_layouts[target.variable as usize].value_type
                    == ValueType::String
                    && end.saturating_sub(start) > 1
                {
                    self.record_approximation("ARRAYSORT", "icu-root-collation", span);
                }
                let mut values = self.read_array_range(&target, start, end);
                values.sort_by(|left, right| {
                    let order = compare_values(left, right);
                    if descending { order.reverse() } else { order }
                });
                self.write_array_range(&target, start, values);
                None
            }
            ExpressionContinuation::ArrayShiftTarget {
                variable,
                shift,
                fill,
                start,
                count,
            } => {
                let target = match self.resolve_mutable_array_slice_target(
                    variable,
                    &values,
                    "ARRAYSHIFT",
                    span,
                ) {
                    Ok(target) => target,
                    Err(event) => return Some(event),
                };
                self.start_values_expression(
                    vec![shift],
                    ExpressionContinuation::ArrayShiftAmount {
                        variable: target.variable,
                        prefix: target.prefix,
                        length: target.length,
                        fill,
                        start,
                        count,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArrayShiftAmount {
                variable,
                prefix,
                length,
                fill,
                start,
                count,
            } => {
                let Some(shift) = values.first().map(|value| active_int32(value.as_int())) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation requires a shift amount",
                        span,
                    ));
                };
                if shift == 0 {
                    return None;
                }
                self.start_values_expression(
                    start.into_iter().collect(),
                    ExpressionContinuation::ArrayShiftStart {
                        variable,
                        prefix,
                        length,
                        shift,
                        fill,
                        count,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArrayShiftApply {
                variable,
                prefix,
                length,
                shift,
                has_start,
                has_count,
            } => {
                let expected = 1 + usize::from(has_start) + usize::from(has_count);
                if values.len() != expected {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation has an invalid value count",
                        span,
                    ));
                }
                let fill = values[0].clone();
                if let Err(event) = self.validate_array_fill(variable, &fill, span) {
                    return Some(event);
                }
                let mut next = 1;
                let start = if has_start {
                    let value = active_int32(values[next].as_int());
                    next += 1;
                    value
                } else {
                    0
                };
                let count = has_count.then(|| active_int32(values[next].as_int()));
                if start < 0 {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT start is negative", span));
                }
                if count.is_some_and(|count| count < 0) {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT count is negative", span));
                }
                if count == Some(0) {
                    return None;
                }
                let Some((start, end)) = clamped_array_range(start, count, length) else {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT range is invalid", span));
                };
                let target = ArraySliceTarget {
                    variable,
                    prefix,
                    length,
                };
                let mut values = self.read_array_range(&target, start, end);
                let original = values.clone();
                for (offset, value) in values.iter_mut().enumerate() {
                    let source = i64::try_from(offset)
                        .ok()
                        .and_then(|offset| offset.checked_sub(shift))
                        .and_then(|source| usize::try_from(source).ok())
                        .filter(|source| *source < original.len());
                    *value = source.map_or_else(|| fill.clone(), |source| original[source].clone());
                }
                self.write_array_range(&target, start, values);
                None
            }
            ExpressionContinuation::ArrayShiftStart {
                variable,
                prefix,
                length,
                shift,
                fill,
                count,
            } => {
                if values.len() > 1 {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation has an invalid start value count",
                        span,
                    ));
                }
                let start = values
                    .first()
                    .map_or(0, |value| active_int32(value.as_int()));
                if start < 0 {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT start is negative", span));
                }
                let has_count = count.is_some();
                self.start_values_expression(
                    count.into_iter().collect(),
                    ExpressionContinuation::ArrayShiftCount {
                        variable,
                        prefix,
                        length,
                        shift,
                        fill,
                        start,
                        has_count,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArrayShiftCount {
                variable,
                prefix,
                length,
                shift,
                fill,
                start,
                has_count,
            } => {
                if values.len() != usize::from(has_count) {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation has an invalid count value count",
                        span,
                    ));
                }
                let count = has_count.then(|| active_int32(values[0].as_int()));
                if count.is_some_and(|count| count < 0) {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT count is negative", span));
                }
                if count == Some(0) {
                    return None;
                }
                self.start_values_expression(
                    vec![fill],
                    ExpressionContinuation::ArrayShiftFillAfterRange {
                        variable,
                        prefix,
                        length,
                        shift,
                        start,
                        count,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArrayShiftFillAfterRange {
                variable,
                prefix,
                length,
                shift,
                start,
                count,
            } => {
                let Some(fill) = values.into_iter().next() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation requires a fill value",
                        span,
                    ));
                };
                if let Err(event) = self.validate_array_fill(variable, &fill, span) {
                    return Some(event);
                }
                let Some((start, end)) = clamped_array_range(start, count, length) else {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT range is invalid", span));
                };
                let target = ArraySliceTarget {
                    variable,
                    prefix,
                    length,
                };
                let mut values = self.read_array_range(&target, start, end);
                let original = values.clone();
                for (offset, value) in values.iter_mut().enumerate() {
                    let source = i64::try_from(offset)
                        .ok()
                        .and_then(|offset| offset.checked_sub(shift))
                        .and_then(|source| usize::try_from(source).ok())
                        .filter(|source| *source < original.len());
                    *value = source.map_or_else(|| fill.clone(), |source| original[source].clone());
                }
                self.write_array_range(&target, start, values);
                None
            }
            ExpressionContinuation::ArrayShiftRange {
                variable,
                prefix,
                length,
                shift,
                fill,
                has_start,
                has_count,
            } => {
                let expected = usize::from(has_start) + usize::from(has_count);
                if values.len() != expected {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation has an invalid range value count",
                        span,
                    ));
                }
                let mut next = 0;
                let start = if has_start {
                    let value = active_int32(values[next].as_int());
                    next += 1;
                    value
                } else {
                    0
                };
                let count = has_count.then(|| active_int32(values[next].as_int()));
                if start < 0 {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT start is negative", span));
                }
                if count.is_some_and(|count| count < 0) {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT count is negative", span));
                }
                if count == Some(0) {
                    return None;
                }
                let Some((start, end)) = clamped_array_range(start, count, length) else {
                    return Some(self.fault("E_ARRAY_RANGE", "ARRAYSHIFT range is invalid", span));
                };
                self.start_values_expression(
                    vec![fill],
                    ExpressionContinuation::ArrayShiftFill {
                        variable,
                        prefix,
                        length,
                        shift,
                        start,
                        end,
                    },
                    span,
                )
            }
            ExpressionContinuation::ArrayShiftFill {
                variable,
                prefix,
                length,
                shift,
                start,
                end,
            } => {
                let Some(fill) = values.into_iter().next() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "ARRAYSHIFT continuation requires a fill value",
                        span,
                    ));
                };
                if let Err(event) = self.validate_array_fill(variable, &fill, span) {
                    return Some(event);
                }
                let target = ArraySliceTarget {
                    variable,
                    prefix,
                    length,
                };
                let mut values = self.read_array_range(&target, start, end);
                let original = values.clone();
                for (offset, value) in values.iter_mut().enumerate() {
                    let source = i64::try_from(offset)
                        .ok()
                        .and_then(|offset| offset.checked_sub(shift))
                        .and_then(|source| usize::try_from(source).ok())
                        .filter(|source| *source < original.len());
                    *value = source.map_or_else(|| fill.clone(), |source| original[source].clone());
                }
                self.write_array_range(&target, start, values);
                None
            }
            ExpressionContinuation::AddCharacters {
                expressions,
                next,
                special,
            } => characters::finish_add_characters(self, values, expressions, next, special, span),
            ExpressionContinuation::AddCopyCharacters { expressions, next } => {
                characters::finish_add_copy_characters(self, values, expressions, next, span)
            }
            ExpressionContinuation::CharacterOperation { operation } => {
                characters::finish_character_operation(self, values, operation, span)
            }
            ExpressionContinuation::PickupCharacters {
                expressions,
                allow_negative,
                next,
                slots,
                initial_count,
            } => characters::finish_pickup_characters(
                self,
                values,
                expressions,
                allow_negative,
                next,
                slots,
                initial_count,
                span,
            ),
            ExpressionContinuation::SortCharacters {
                variable,
                descending,
            } => characters::finish_sort_characters(self, values, variable, descending, span),
            ExpressionContinuation::ParameterUpdate => {
                characters::finish_parameter_update(self, values, span)
            }
            ExpressionContinuation::SetInternal { variable } => {
                let [value] = values.as_slice() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "internal assignment requires one value",
                        span,
                    ));
                };
                self.set_checked(variable, Vec::new(), value.clone(), span)
                    .err()
            }
            ExpressionContinuation::SetManyTarget {
                variable,
                expressions,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let dimensions = self
                    .resolved_layout(variable)
                    .map(|layout| layout.dimensions.clone())
                    .unwrap_or_default();
                let character = self
                    .resolved_layout(variable)
                    .is_some_and(|layout| layout.character);
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let indices = if character {
                    match self.normalize_variable_indices(variable, &indices, span) {
                        Ok(indices) => indices,
                        Err(event) => return Some(event),
                    }
                } else {
                    normalized_multi_indices(&dimensions, indices)
                };
                let expression = expressions.first().cloned()?;
                self.start_values_expression(
                    vec![expression],
                    ExpressionContinuation::SetManyValue {
                        variable,
                        indices,
                        expressions,
                        next: 1,
                    },
                    span,
                )
            }
            ExpressionContinuation::SetManyValue {
                variable,
                mut indices,
                expressions,
                next,
            } => {
                let Some(value) = values.first().cloned() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "multiple assignment continuation requires one value",
                        span,
                    ));
                };
                if let Err(event) = self.set_checked(variable, indices.clone(), value, span) {
                    return Some(event);
                }
                if !advance_last_index(&mut indices) {
                    return Some(self.fault(
                        "E_ASSIGN_RANGE",
                        "multiple assignment requires an array target",
                        span,
                    ));
                }
                let expression = expressions.get(next).cloned()?;
                self.start_values_expression(
                    vec![expression],
                    ExpressionContinuation::SetManyValue {
                        variable,
                        indices,
                        expressions,
                        next: next + 1,
                    },
                    span,
                )
            }
            ExpressionContinuation::SetManyValues { target } => self.start_values_expression(
                target.indices,
                ExpressionContinuation::SetManyApply {
                    variable: target.variable,
                    values,
                },
                span,
            ),
            ExpressionContinuation::SetManyApply {
                variable,
                values: assignments,
            } => {
                let variable = match self.resolve_reference_checked(variable, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let dimensions = self
                    .resolved_layout(variable)
                    .map(|layout| layout.dimensions.clone())
                    .unwrap_or_default();
                let character = self
                    .resolved_layout(variable)
                    .is_some_and(|layout| layout.character);
                let supplied_dimensions = values.len();
                let mut indices = Vec::with_capacity(supplied_dimensions);
                for (dimension, index) in values.into_iter().enumerate() {
                    match self.variable_index(variable, dimension, supplied_dimensions, index, span)
                    {
                        Ok(index) => indices.push(index),
                        Err(event) => return Some(event),
                    }
                }
                let mut indices = if character {
                    match self.normalize_variable_indices(variable, &indices, span) {
                        Ok(indices) => indices,
                        Err(event) => return Some(event),
                    }
                } else {
                    normalized_multi_indices(&dimensions, indices)
                };
                for (offset, value) in assignments.into_iter().enumerate() {
                    if offset > 0 && !advance_last_index(&mut indices) {
                        return Some(self.fault(
                            "E_ASSIGN_RANGE",
                            "multiple assignment requires an array target",
                            span,
                        ));
                    }
                    if let Err(event) = self.set_checked(variable, indices.clone(), value, span) {
                        return Some(event);
                    }
                }
                None
            }
            ExpressionContinuation::DeclareDynamic { variable } => {
                let Some(value) = values.first().cloned() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "dynamic declaration continuation requires one value",
                        span,
                    ));
                };
                self.set_checked(variable, vec![0], value, span).err()
            }
            ExpressionContinuation::FrameInitializer {
                call,
                variables,
                variable_index,
                value_index,
            } => self.finish_frame_initializer(
                call,
                variables,
                variable_index,
                value_index,
                values,
                span,
            ),
            ExpressionContinuation::InitializeLocal { variable } => {
                let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
                    return Some(self.fault(
                        "E_DIM_INITIALIZER_TARGET",
                        "local initializer target is invalid",
                        span,
                    ));
                };
                let dimensions = layout.dimensions.clone();
                for (index, value) in values.into_iter().enumerate() {
                    let indices = if dimensions.is_empty() {
                        Vec::new()
                    } else if let Some(indices) = crate::store::unflatten_index(&dimensions, index)
                    {
                        indices
                    } else {
                        break;
                    };
                    if let Err(event) = self.set_checked(variable, indices, value, span) {
                        return Some(event);
                    }
                }
                None
            }
            ExpressionContinuation::DynamicGoto {
                optional,
                missing_target,
            } => {
                let Some(name) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "dynamic GOTO continuation requires a label",
                        span,
                    ));
                };
                let Some(raw_name) = dynamic_name_string(name) else {
                    if let Some(target) = missing_target {
                        self.pc = target;
                        return None;
                    }
                    if optional {
                        return None;
                    }
                    return Some(self.fault(
                        "E_GOTO_UNKNOWN",
                        "unknown local label <invalid UTF-16>",
                        span,
                    ));
                };
                let raw_name = raw_name.trim_start_matches('$');
                let name = self
                    .program
                    .project_config
                    .variable_name_key_preserving_whitespace(raw_name);
                let target = self
                    .current_function
                    .and_then(|function| self.program.function(function))
                    .and_then(|function| {
                        function
                            .labels
                            .binary_search_by_key(&name.as_str(), |label| label.name.as_str())
                            .ok()
                            .map(|index| function.labels[index].target)
                    });
                if let Some(target) = target {
                    self.pc = target;
                    None
                } else if let Some(target) = missing_target {
                    self.pc = target;
                    None
                } else if optional {
                    None
                } else {
                    let message = format!("unknown local label {name}");
                    Some(self.fault("E_GOTO_UNKNOWN", &message, span))
                }
            }
            ExpressionContinuation::VarSetTarget {
                variable,
                value,
                start,
                end,
            } => variables::finish_varset_target(self, values, variable, value, start, end, span),
            ExpressionContinuation::VarSetApply {
                variable,
                indices,
                has_value,
                has_start,
                has_end,
            } => variables::finish_varset_apply(
                self,
                values,
                variables::VarSetApplyContext {
                    variable,
                    indices,
                    has_value,
                    has_start,
                    has_end,
                },
                span,
            ),
            ExpressionContinuation::CharacterVarSet {
                variable,
                has_start,
                has_end,
                has_value,
            } => variables::finish_character_varset(
                self, values, variable, has_start, has_end, has_value, span,
            ),
            ExpressionContinuation::BindReferenceName { target } => {
                let Some(name) = values.first() else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "reference binding continuation requires one value",
                        span,
                    ));
                };
                let source =
                    dynamic_name_string(name).and_then(|name| self.resolve_variable(&name));
                self.bind_reference_variable(target, source, span).err()
            }
            ExpressionContinuation::Split {
                target,
                count,
                count_index_count,
            } => {
                if values.len() != 2 + count_index_count {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "SPLIT continuation has an invalid value count",
                        span,
                    ));
                }
                let value = values[0].as_era_string();
                let separator = values[1].as_era_string();
                let parts = split_era_string(&value, &separator);
                let count = match self.resolve_reference_checked(count, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let count_indices = match self.resolve_target_indices(count, &values[2..], span) {
                    Ok(indices) => indices,
                    Err(event) => return Some(event),
                };
                if let Err(event) =
                    self.set_checked(count, count_indices, Value::Int(parts.len() as i64), span)
                {
                    return Some(event);
                }
                let variable = match self.resolve_reference_checked(target, span) {
                    Ok(variable) => variable,
                    Err(event) => return Some(event),
                };
                let Some(layout) = self.resolved_layout(variable).cloned() else {
                    return Some(self.fault(
                        "E_VARIABLE_ID",
                        "invalid SPLIT destination variable",
                        span,
                    ));
                };
                if layout.character && self.data.character_count == 0 {
                    return Some(self.fault(
                        "E_CHARACTER_RANGE",
                        "SPLIT character destination requires character 0",
                        span,
                    ));
                }
                let mut indices = vec![0; layout.dimensions.len() + usize::from(layout.character)];
                let capacity = layout.dimensions.first().copied().unwrap_or(0) as usize;
                for part in parts.iter().take(capacity) {
                    if let Err(event) = self.set_checked(
                        variable,
                        indices.clone(),
                        Value::String(part.clone()),
                        span,
                    ) {
                        return Some(event);
                    }
                    if !advance_last_index(&mut indices) {
                        break;
                    }
                }
                None
            }
            ExpressionContinuation::HtmlTagSplit {
                output,
                count,
                count_index_count,
            } => xml::finish_html_tag_split(self, values, output, count, count_index_count, span),
            ExpressionContinuation::Call {
                function,
                jobs,
                prepared,
                tail,
            } => calls::finish_call(self, values, function, jobs, prepared, tail, span),
            ExpressionContinuation::CallDefault {
                entry,
                jobs,
                next,
                non_suspending,
            } => {
                if values.len() != 1 {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "CALL default continuation has an invalid value count",
                        span,
                    ));
                }
                let Some(job) = jobs.get(next.saturating_sub(1)) else {
                    return Some(self.fault(
                        "E_EXPR_STATE",
                        "CALL default continuation has an invalid parameter index",
                        span,
                    ));
                };
                if let Err(event) = self.bind_default_argument(&job.target, values[0].clone(), span)
                {
                    return Some(event);
                }
                if let Some(next_job) = jobs.get(next) {
                    self.start_values_expression(
                        vec![next_job.code.clone()],
                        ExpressionContinuation::CallDefault {
                            entry,
                            jobs,
                            next: next + 1,
                            non_suspending,
                        },
                        span,
                    )
                } else {
                    self.pc = entry;
                    None
                }
            }
            ExpressionContinuation::BackgroundImage { command } => {
                host::finish_background_image(self, values, command, span)
            }
            ExpressionContinuation::DynamicCall {
                arguments,
                tail,
                optional,
                expression_only,
                missing_target,
            } => calls::finish_dynamic_call(
                self,
                values,
                calls::DynamicCallContext {
                    arguments: arguments.into(),
                    tail,
                    optional,
                    expression_only,
                    missing_target,
                },
                span,
            ),
        }
    }

    fn times_static_value(
        &self,
        current: i64,
        factor_bits: u64,
        span: Span,
    ) -> Result<i64, VmEvent> {
        let factor_value = f64::from_bits(factor_bits);
        let legacy_cast = |value: f64| {
            if !value.is_finite()
                || !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value)
            {
                i64::MIN
            } else {
                value as i64
            }
        };
        if self
            .program
            .project_config
            .runtime_flag("TimesNotRigorousCalculation")
        {
            return Ok(legacy_cast(current as f64 * factor_value));
        }
        if !crate::data_table::DecimalValue::float_in_range(factor_value) {
            return Err(self.fault(
                "E_TIMES_FACTOR",
                "TIMES factor is outside decimal range",
                span,
            ));
        }
        let Some(factor) =
            crate::data_table::DecimalValue::parse_dotnet_float(&format!("{factor_value:.14e}"))
        else {
            return Err(self.fault(
                "E_TIMES_FACTOR",
                "TIMES factor is outside decimal range",
                span,
            ));
        };
        let current_value = current;
        let Some(current) = crate::data_table::DecimalValue::new(i128::from(current_value), 0)
        else {
            return Err(self.fault(
                "E_TIMES_OVERFLOW",
                "TIMES value overflows decimal range",
                span,
            ));
        };
        let fallback = || legacy_cast(current_value as f64 * factor_value);
        let Some(value) = current.checked_mul(factor) else {
            return Err(self.fault(
                "E_TIMES_OVERFLOW",
                "TIMES result overflows decimal range",
                span,
            ));
        };
        if let Some(value) = value.trunc_to_i64() {
            return Ok(value);
        }
        Ok(value
            .to_string()
            .parse::<f64>()
            .map(legacy_cast)
            .unwrap_or_else(|_| fallback()))
    }
}

fn active_int32(value: i64) -> i64 {
    i64::from(value as i32)
}

fn split_era_string(
    value: &brera_core::EraString,
    separator: &brera_core::EraString,
) -> Vec<brera_core::EraString> {
    let value = value.to_utf16();
    let separator = separator.to_utf16();
    if separator.is_empty() {
        return vec![brera_core::EraString::from_utf16(value)];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index + separator.len() <= value.len() {
        if value[index..index + separator.len()] == separator {
            parts.push(brera_core::EraString::from_utf16(
                value[start..index].iter().copied(),
            ));
            index += separator.len();
            start = index;
        } else {
            index += 1;
        }
    }
    parts.push(brera_core::EraString::from_utf16(
        value[start..].iter().copied(),
    ));
    parts
}
