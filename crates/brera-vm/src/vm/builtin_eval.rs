use super::*;

impl Vm {
    pub(super) fn varsize_target(&self, value: &Value, span: Span) -> Result<VariableId, VmEvent> {
        let Some(name) = dynamic_name_string(value) else {
            return Err(self.fault(
                "E_VARSIZE_VARIABLE",
                "VARSIZE variable does not exist: <invalid UTF-16>",
                span,
            ));
        };
        let Some(variable) = self.resolve_variable_name(&name) else {
            return Err(self.fault(
                "E_VARSIZE_VARIABLE",
                &format!("VARSIZE variable does not exist: {name}"),
                span,
            ));
        };
        if self
            .program
            .variable_layouts
            .get(variable as usize)
            .is_some_and(|layout| layout.forbidden)
        {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        Ok(variable)
    }

    pub(super) fn eval_builtin(
        &mut self,
        id: u32,
        args: &[Value],
        span: Span,
    ) -> Result<Value, VmEvent> {
        self.record_builtin(id);
        let spec = BUILTINS
            .get(id as usize)
            .filter(|spec| spec.id == id)
            .ok_or_else(|| self.fault("E_BUILTIN_ID", "invalid builtin id", span))?;
        let name = spec.name;
        if matches!(id, builtin_id::STRLENS | builtin_id::STRLENSU) {
            if args.len() != 1 {
                return Err(self.fault(
                    "E_BUILTIN_ARITY",
                    &format!("{name} expects 1..=1 arguments, got {}", args.len()),
                    span,
                ));
            }
            let value = args[0].as_era_string();
            return Ok(Value::Int(if id == builtin_id::STRLENSU {
                value.utf16_len() as i64
            } else {
                encoded_length(&value, self.program.project_config.east_asian_language)
            }));
        }
        if matches!(
            id,
            builtin_id::XML_ADDATTRIBUTE
                | builtin_id::XML_ADDATTRIBUTE_BYNAME
                | builtin_id::XML_ADDNODE
                | builtin_id::XML_ADDNODE_BYNAME
                | builtin_id::XML_DOCUMENT
                | builtin_id::XML_GET
                | builtin_id::XML_GET_BYNAME
                | builtin_id::XML_REMOVEATTRIBUTE
                | builtin_id::XML_REMOVEATTRIBUTE_BYNAME
                | builtin_id::XML_REMOVENODE
                | builtin_id::XML_REMOVENODE_BYNAME
                | builtin_id::XML_REPLACE
                | builtin_id::XML_REPLACE_BYNAME
                | builtin_id::XML_SET
                | builtin_id::XML_SET_BYNAME
                | builtin_id::XML_TOSTR
        ) {
            self.record_approximation(name, "canonical-xml-lexical-form", span);
        }
        if matches!(
            id,
            builtin_id::DT_FROMXML | builtin_id::MAP_FROMXML | builtin_id::XML_DOCUMENT
        ) && args
            .iter()
            .any(|value| value.as_string().contains("<!DOCTYPE"))
        {
            self.record_approximation(name, "secure-xml-no-dtd", span);
        }
        if id == builtin_id::COLOR_FROMNAME
            && args.first().is_some_and(|value| {
                matches!(
                    value.as_string().to_ascii_uppercase().as_str(),
                    "ACTIVECAPTION"
                        | "ACTIVECAPTIONTEXT"
                        | "APPWORKSPACE"
                        | "CONTROL"
                        | "CONTROLTEXT"
                        | "DESKTOP"
                        | "HIGHLIGHT"
                        | "HIGHLIGHTTEXT"
                        | "INACTIVECAPTION"
                        | "INACTIVECAPTIONTEXT"
                        | "INFO"
                        | "INFOTEXT"
                        | "MENU"
                        | "MENUTEXT"
                        | "WINDOW"
                        | "WINDOWFRAME"
                        | "WINDOWTEXT"
                )
            })
        {
            self.record_approximation(name, "browser-system-colors", span);
        }
        if id != builtin_id::UNICODE {
            match crate::pure_builtin::evaluate(id, args) {
                Ok(Some(value)) => return Ok(value),
                Ok(None) => {}
                Err(error) => return Err(self.fault(error.code, &error.message, span)),
            }
        }
        if spec.suspension == BuiltinSuspension::Host {
            return Err(self.fault(
                "E_EXPR_SUSPEND_CONTEXT",
                "host builtin requires a resumable expression context",
                span,
            ));
        }
        if let Some(result) = self.eval_data_table_builtin(id, args, name, span) {
            return result;
        }
        if let Some(result) = self.eval_xml_builtin(id, args, name, span) {
            return result;
        }
        if let Some(result) = self.eval_map_builtin(id, args, name, span) {
            return result;
        }
        let int = |index: usize| args.get(index).map_or(0, Value::as_int);
        let string = |index: usize| args.get(index).map_or_else(String::new, Value::as_string);
        let arity = |min: usize, max: usize| {
            if (min..=max).contains(&args.len()) {
                Ok(())
            } else {
                Err(self.fault(
                    "E_BUILTIN_ARITY",
                    &format!("{name} expects {min}..={max} arguments, got {}", args.len()),
                    span,
                ))
            }
        };
        match id {
            builtin_id::TR_NAME => {
                arity(2, 2)?;
                self.translate_name(&args[0], &args[1], span)
            }
            builtin_id::CLEARMEMORY => {
                arity(0, 0)?;
                self.record_approximation("CLEARMEMORY", "browser-no-working-set-gc", span);
                Ok(Value::Int(0))
            }
            builtin_id::BITMAP_CACHE_ENABLE => {
                arity(1, 1)?;
                Ok(Value::Int(0))
            }
            builtin_id::FLOWINPUT => {
                arity(1, 4)?;
                self.flow_input.default_integer = int(0);
                if args.len() >= 2 {
                    self.flow_input.enabled = int(1) != 0;
                }
                if args.len() >= 3 {
                    self.flow_input.allow_skip = int(2) != 0;
                }
                if args.len() >= 4 {
                    self.flow_input.force_skip = int(3) != 0;
                }
                Ok(Value::Int(0))
            }
            builtin_id::FLOWINPUTS => {
                arity(1, 2)?;
                self.flow_input.string_mode = int(0) != 0;
                if args.len() >= 2 {
                    self.flow_input.default_string = args[1].as_era_string();
                }
                Ok(Value::Int(0))
            }
            builtin_id::HOTKEY_STATE_INIT => {
                arity(1, 1)?;
                let size = usize::try_from(int(0)).map_err(|_| {
                    self.fault(
                        "E_HOTKEY_SIZE",
                        "HOTKEY_STATE_INIT size must be nonnegative",
                        span,
                    )
                })?;
                if size > MAX_HOTKEY_STATE_VALUES {
                    return Err(self.fault(
                        "E_HOTKEY_SIZE",
                        "HOTKEY_STATE_INIT size exceeds the runtime limit",
                        span,
                    ));
                }
                let mut values = Vec::new();
                values.try_reserve_exact(size).map_err(|_| {
                    self.fault(
                        "E_HOTKEY_SIZE",
                        "HOTKEY_STATE_INIT could not allocate the requested state array",
                        span,
                    )
                })?;
                values.resize(size, 0);
                self.hotkey_state = Some(values);
                Ok(Value::Int(0))
            }
            builtin_id::HOTKEY_STATE => {
                arity(2, 2)?;
                let index = usize::try_from(int(0)).map_err(|_| {
                    self.fault(
                        "E_HOTKEY_INDEX",
                        "HOTKEY_STATE index must be nonnegative",
                        span,
                    )
                })?;
                let Some(values) = self.hotkey_state.as_mut() else {
                    return Err(self.fault(
                        "E_HOTKEY_UNINITIALIZED",
                        "HOTKEY_STATE_INIT must be called before HOTKEY_STATE",
                        span,
                    ));
                };
                let Some(slot) = values.get_mut(index) else {
                    return Err(self.fault(
                        "E_HOTKEY_INDEX",
                        "HOTKEY_STATE index is outside the initialized state array",
                        span,
                    ));
                };
                *slot = int(1);
                Ok(Value::Int(0))
            }
            builtin_id::GETCOLOR => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.foreground_color)))
            }
            builtin_id::GETBGCOLOR => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.background_color)))
            }
            builtin_id::GETDEFCOLOR => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(
                    self.program.project_config.foreground_color,
                )))
            }
            builtin_id::GETDEFBGCOLOR => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(
                    self.program.project_config.background_color,
                )))
            }
            builtin_id::GETFOCUSCOLOR => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(
                    self.program.project_config.focus_color,
                )))
            }
            builtin_id::ISDEFINED => {
                arity(1, 1)?;
                if dynamic_name_string(&args[0]).is_none() {
                    return Ok(Value::Int(0));
                }
                let name = self.program.project_config.variable_name_key(&string(0));
                Ok(Value::Int(i64::from(self.program.macro_names.iter().any(
                    |macro_name| self.program.project_config.variable_name_key(macro_name) == name,
                ))))
            }
            builtin_id::SAVENOS => {
                arity(0, 0)?;
                Ok(Value::Int(self.program.project_config.save_data_count))
            }
            builtin_id::PRINTCPERLINE => {
                arity(0, 0)?;
                Ok(Value::Int(self.program.project_config.print_c_per_line))
            }
            builtin_id::PRINTCLENGTH => {
                arity(0, 0)?;
                Ok(Value::Int(self.program.project_config.print_c_length))
            }
            builtin_id::GETNUMB => {
                arity(2, 2)?;
                let Some(table) = dynamic_name_string(&args[0]) else {
                    return Err(self.fault(
                        "E_GETNUMB_VARIABLE",
                        "GETNUMB variable does not exist: <invalid UTF-16>",
                        span,
                    ));
                };
                let Some(variable) = self.resolve_variable_name(&table) else {
                    if (self.program.project_config.runtime_flag("IgnoreCase")
                        || table == table.to_uppercase())
                        && brera_core::variable(&table).is_some()
                    {
                        return Ok(Value::Int(-1));
                    }
                    return Err(self.fault(
                        "E_GETNUMB_VARIABLE",
                        &format!("GETNUMB variable does not exist: {table}"),
                        span,
                    ));
                };
                Ok(Value::Int(self.named_index(
                    variable,
                    &args[1].as_era_string(),
                    None,
                    span,
                )?))
            }
            builtin_id::EXISTVAR => {
                arity(1, 1)?;
                if dynamic_name_string(&args[0]).is_none() {
                    return Ok(Value::Int(0));
                }
                let Some(variable) = self.resolve_variable_name(&string(0)) else {
                    return Ok(Value::Int(0));
                };

                let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
                    return Ok(Value::Int(0));
                };
                if layout.forbidden {
                    return Ok(Value::Int(0));
                }
                let mut result = match layout.value_type {
                    ValueType::Integer => 1,
                    ValueType::String => 2,
                };
                if layout.constant {
                    result |= 4;
                }
                match layout.dimensions.len() {
                    2 => result |= 8,
                    3 => result |= 16,
                    _ => {}
                }
                Ok(Value::Int(result))
            }
            builtin_id::VARSIZE => {
                arity(1, 2)?;
                let variable = self.varsize_target(&args[0], span)?;

                let name = dynamic_name_string(&args[0]).expect("validated variable name");
                let mut dimension = i64::from(int(1) as i32);
                if dimension < 0 {
                    return Err(self.fault(
                        "E_VARSIZE_DIMENSION",
                        "VARSIZE dimension cannot be negative",
                        span,
                    ));
                }
                if self.program.project_config.varsize_erd && dimension > 0 {
                    dimension -= 1;
                }
                let variable = self.resolve_reference_checked(variable, span)?;
                let layout = self
                    .resolved_layout(variable)
                    .expect("resolved variable layout");
                if layout.forbidden {
                    return Err(self.fault(
                        "E_FORBIDDEN_VARIABLE",
                        "variable is prohibited by VariableSize.csv",
                        span,
                    ));
                }
                if layout.computed == ComputedVariable::Random {
                    return Err(self.fault(
                        "E_VARSIZE_ARRAY",
                        "VARSIZE cannot query the RAND pseudo variable",
                        span,
                    ));
                }
                let Some(size) = layout.dimensions.get(dimension as usize).copied() else {
                    return Err(self.fault(
                        "E_VARSIZE_DIMENSION",
                        &format!("VARSIZE dimension {dimension} is invalid for {}", name),
                        span,
                    ));
                };
                Ok(Value::Int(i64::from(size)))
            }
            builtin_id::STRLENS => {
                arity(1, 1)?;
                Ok(Value::Int(encoded_length(
                    &args[0].as_era_string(),
                    self.program.project_config.east_asian_language,
                )))
            }
            builtin_id::SUBSTRING => {
                arity(1, 3)?;
                let value = args
                    .first()
                    .map_or_else(brera_core::EraString::new, Value::as_era_string);
                let start = args.get(1).map_or(0, Value::as_int) as i32;
                let length = args.get(2).map_or(-1, Value::as_int) as i32;
                Ok(Value::Text(encoded_substring(
                    &value,
                    start,
                    length,
                    self.program.project_config.east_asian_language,
                )))
            }
            builtin_id::SUBSTRINGU => {
                arity(1, 3)?;
                let value = args
                    .first()
                    .map_or_else(brera_core::EraString::new, Value::as_era_string);
                let start = args.get(1).map_or(0, Value::as_int) as i32;
                let length = args.get(2).map_or(-1, Value::as_int) as i32;
                Ok(Value::Text(utf16_substring(&value, start, length)))
            }
            builtin_id::STRFIND | builtin_id::STRFINDU => {
                arity(2, 3)?;
                let target = args[0].as_era_string();
                let word = args[1].as_era_string();
                let start = args.get(2).map_or(0, Value::as_int) as i32;
                let unicode = id == builtin_id::STRFINDU;
                Ok(Value::Int(string_find(
                    &target,
                    &word,
                    start,
                    unicode,
                    self.program.project_config.east_asian_language,
                )))
            }
            builtin_id::UNICODE => {
                arity(1, 1)?;
                let code = int(0);
                if !(0..=0xffff).contains(&code) {
                    return Err(self.fault(
                        "E_BUILTIN_RANGE",
                        "UNICODE code point is outside the BMP",
                        span,
                    ));
                }
                if (code < 0x1f && !matches!(code, 0x0a | 0x0d)) || (0x7f..=0x9f).contains(&code) {
                    let source = self
                        .program
                        .sources
                        .get(span.source as usize)
                        .map_or("<unknown>", String::as_str);
                    self.output.push(OutputOp::Text {
                        text: format!(
                            "Warn: {source} at line :{}: UNICODE: Passed control character(0x{code:X})",
                            span.line
                        )
                        .into(),
                    });
                    self.output.push(OutputOp::Newline);
                    return Ok(Value::String(String::new()));
                }
                Ok(Value::Text(brera_core::EraString::from_utf16(
                    [code as u16],
                )))
            }
            builtin_id::MONEYSTR => {
                arity(1, 2)?;
                let format = args
                    .get(1)
                    .map_or_else(brera_core::EraString::new, Value::as_era_string);
                let value = crate::pure_builtin::format_integer_era(int(0), &format)
                    .map_err(|error| self.fault(error.code, &error.message, span))?;
                let config = &self.program.project_config;
                let label = brera_core::EraString::from(config.money_label.as_str());
                Ok(Value::Text(if config.money_first {
                    label.concat(&value)
                } else {
                    value.concat(&label)
                }))
            }
            builtin_id::BARSTR => {
                arity(3, 3)?;
                create_bar(
                    int(0),
                    int(1),
                    int(2),
                    self.program.project_config.bar_char1,
                    self.program.project_config.bar_char2,
                )
                .map(Value::String)
                .map_err(|message| self.fault("E_BAR_RANGE", message, span))
            }
            builtin_id::GETPALAMLV | builtin_id::GETEXPLV => {
                arity(2, 2)?;
                let variable_name = if id == builtin_id::GETPALAMLV {
                    "PALAMLV"
                } else {
                    "EXPLV"
                };
                let max_level = int(1);
                let Some(variable) = self.variable_ids.get(variable_name).copied() else {
                    return Ok(Value::Int(0));
                };
                let size = self
                    .program
                    .variable_layouts
                    .get(variable as usize)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
                    .unwrap_or(0);
                if max_level < 0 || max_level as u32 >= size {
                    return Err(self.fault(
                        "E_BUILTIN_RANGE",
                        &format!("{variable_name} max level is out of range: {max_level}"),
                        span,
                    ));
                }
                for level in 0..max_level {
                    if int(0) < self.get(variable, &[level + 1]).as_int() {
                        return Ok(Value::Int(level));
                    }
                }
                Ok(Value::Int(max_level))
            }
            builtin_id::CSVNAME
            | builtin_id::CSVCALLNAME
            | builtin_id::CSVNICKNAME
            | builtin_id::CSVMASTERNAME => {
                arity(1, 2)?;
                let variable_name = name.strip_prefix("CSV").unwrap_or_default();
                let special = args.get(1).is_some_and(|_| int(1) != 0);
                if special && !self.program.project_config.sp_characters {
                    return Err(self.fault(
                        "E_SP_CHARACTER_DISABLED",
                        "SP character support is disabled",
                        span,
                    ));
                }
                let Some(template) = self.character_template(int(0), special) else {
                    return Err(self.fault(
                        "E_CSV_CHARACTER",
                        &format!("character CSV template does not exist: {}", int(0)),
                        span,
                    ));
                };
                let value = template
                    .values
                    .iter()
                    .rev()
                    .find(|value| {
                        value.indices.is_empty()
                            && self
                                .program
                                .variables
                                .get(value.variable as usize)
                                .is_some_and(|name| name == variable_name)
                    })
                    .and_then(|value| match &value.value {
                        InitialValue::String(value) => Some(value.clone()),
                        InitialValue::Int(_) => None,
                    })
                    .unwrap_or_default();
                Ok(Value::String(value))
            }
            builtin_id::GETCHARA | builtin_id::GETSPCHARA => {
                let is_sp_only = id == builtin_id::GETSPCHARA;
                arity(1, if is_sp_only { 1 } else { 2 })?;
                if is_sp_only && !self.program.project_config.sp_characters {
                    return Err(self.fault(
                        "E_SP_CHARACTER_DISABLED",
                        "SP character support is disabled",
                        span,
                    ));
                }
                let csv_no = int(0);
                let result = if !self.program.project_config.sp_characters {
                    self.find_character(csv_no, None)
                } else if is_sp_only {
                    self.find_character(csv_no, Some(true))
                } else if args.get(1).is_some_and(|_| int(1) != 0) {
                    self.find_character(csv_no, Some(false))
                        .or_else(|| self.find_character(csv_no, Some(true)))
                } else {
                    self.find_character(csv_no, Some(false))
                };
                Ok(Value::Int(result.map_or(-1, i64::from)))
            }
            builtin_id::EXISTCSV => {
                arity(1, 2)?;
                let special = args.get(1).is_some_and(|_| int(1) != 0);
                if special && !self.program.project_config.sp_characters {
                    return Err(self.fault(
                        "E_SP_CHARACTER_DISABLED",
                        "SP character support is disabled",
                        span,
                    ));
                }
                Ok(Value::Int(i64::from(
                    self.character_template(int(0), special).is_some(),
                )))
            }
            builtin_id::ERDNAME => {
                arity(2, 3)?;
                let variable = u32::try_from(int(0)).ok();
                let index = int(1);
                let dimension = int(2);
                if args.len() == 3 && dimension < 1 {
                    return Err(self.fault(
                        "E_ERDNAME_DIMENSION",
                        "ERDNAME dimension must be at least 1",
                        span,
                    ));
                }
                let value = variable
                    .and_then(|variable| {
                        let character = self
                            .program
                            .variable_layouts
                            .get(variable as usize)
                            .is_some_and(|layout| layout.character);
                        let dimension = if args.len() == 3 {
                            u32::try_from(dimension - 1).ok()?
                        } else {
                            0
                        } + u32::from(character);
                        self.program.index_names.iter().find(|entry| {
                            entry.variable == variable
                                && entry.dimension == dimension
                                && entry.index == index
                        })
                    })
                    .map_or_else(String::new, |entry| entry.name.clone());
                Ok(Value::String(value))
            }
            builtin_id::CSVBASE
            | builtin_id::CSVABL
            | builtin_id::CSVTALENT
            | builtin_id::CSVMARK
            | builtin_id::CSVEXP
            | builtin_id::CSVRELATION
            | builtin_id::CSVJUEL
            | builtin_id::CSVEQUIP
            | builtin_id::CSVCFLAG
            | builtin_id::CSVCSTR => {
                arity(2, 3)?;
                let variable_name = match id {
                    builtin_id::CSVBASE => "MAXBASE",
                    builtin_id::CSVCSTR => "CSTR",
                    _ => name.strip_prefix("CSV").unwrap_or_default(),
                };
                let string_result = id == builtin_id::CSVCSTR;
                let special = args.get(2).is_some_and(|_| int(2) != 0);
                if special && !self.program.project_config.sp_characters {
                    return Err(self.fault(
                        "E_SP_CHARACTER_DISABLED",
                        "SP character support is disabled",
                        span,
                    ));
                }
                let Some(template) = self.character_template(int(0), special) else {
                    return Err(self.fault(
                        "E_CSV_CHARACTER",
                        &format!("character CSV template does not exist: {}", int(0)),
                        span,
                    ));
                };
                let variable = self.variable_ids.get(variable_name).copied();
                let has_string_data = string_result
                    && template
                        .values
                        .iter()
                        .any(|value| Some(value.variable) == variable);
                if !string_result || has_string_data {
                    let size = variable
                        .and_then(|variable| self.program.variable_layouts.get(variable as usize))
                        .cloned()
                        .or_else(|| {
                            brera_core::variable(variable_name)
                                .map(brera_core::VariableLayout::from)
                        })
                        .and_then(|layout| layout.dimensions.first().copied())
                        .unwrap_or(0);
                    let index = int(1);
                    if index < 0 || index >= i64::from(size) {
                        return Err(self.fault(
                            "E_CSV_INDEX",
                            &format!("{name} index is out of range: {index}"),
                            span,
                        ));
                    }
                }
                let value = template
                    .values
                    .iter()
                    .rev()
                    .find(|value| value.indices == [int(1)] && Some(value.variable) == variable)
                    .map(|value| match &value.value {
                        InitialValue::Int(value) => Value::Int(*value),
                        InitialValue::String(value) => Value::String(value.clone()),
                    })
                    .unwrap_or_else(|| {
                        if string_result {
                            Value::String(String::new())
                        } else {
                            Value::Int(0)
                        }
                    });
                Ok(value)
            }
            builtin_id::RAND => {
                arity(1, 2)?;
                let (min, max) = if args.len() == 1 {
                    (0, int(0))
                } else {
                    (int(0), int(1))
                };
                let range = max.checked_sub(min).filter(|value| *value > 0);
                let Some(value) = range.and_then(|range| self.data.rng.next_int(range)) else {
                    return Err(self.fault(
                        "E_BUILTIN_RANGE",
                        "RAND maximum must exceed its minimum without overflowing i64",
                        span,
                    ));
                };
                Ok(Value::Int(value + min))
            }
            builtin_id::CURRENTALIGN => {
                arity(0, 0)?;
                Ok(Value::String(self.alignment.clone()))
            }
            builtin_id::CURRENTREDRAW => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.output.redraw())))
            }
            builtin_id::SETANIMETIMER => {
                arity(1, 1)?;
                let value = int(0);
                if value < i64::from(i32::MIN) || value > i64::from(i16::MAX) {
                    return Err(self.fault(
                        "E_SETANIMETIMER_RANGE",
                        "SETANIMETIMER interval must be at most 32767 milliseconds",
                        span,
                    ));
                }
                self.animation_interval_ms = if value <= 0 {
                    0
                } else {
                    u16::try_from(value.max(10)).expect("validated animation interval")
                };
                Ok(Value::Int(1))
            }
            builtin_id::MESSKIP | builtin_id::MOUSESKIP => {
                if !args.is_empty() {
                    let name = if id == builtin_id::MOUSESKIP {
                        "MOUSESKIP"
                    } else {
                        "MESSKIP"
                    };
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects 0 arguments, got {}", args.len()),
                        span,
                    ));
                }
                Ok(Value::Int(i64::from(
                    self.message_skip || id == builtin_id::MESSKIP && self.macro_message_skip,
                )))
            }
            builtin_id::GETSTYLE => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.font_style)))
            }
            builtin_id::GETFONT => {
                arity(0, 0)?;
                Ok(Value::String(self.font_name.clone()))
            }
            builtin_id::LINECOUNT => {
                arity(0, 0)?;
                Ok(Value::Int(
                    self.output.projected_line_count(self.line_count),
                ))
            }
            builtin_id::LINEISEMPTY => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.output.line_is_empty())))
            }
            builtin_id::ISSKIP => {
                arity(0, 0)?;
                Ok(Value::Int(i64::from(self.skip_display)))
            }
            builtin_id::GETDOINGFUNCTION => {
                arity(0, 0)?;
                Ok(Value::String(
                    self.current_function
                        .and_then(|id| self.program.function(id))
                        .map_or_else(String::new, |function| {
                            if function.source_name.is_empty() {
                                function.name.clone()
                            } else {
                                function.source_name.clone()
                            }
                        }),
                ))
            }
            builtin_id::GETCONFIG | builtin_id::GETCONFIGS => {
                arity(1, 1)?;
                let key = string(0);
                if key.is_empty() {
                    return Err(self.fault(
                        "E_CONFIG_EMPTY",
                        "GETCONFIG key cannot be empty",
                        span,
                    ));
                }
                let Some(value) = get_config(&self.program.project_config, &key) else {
                    return Err(self.fault(
                        "E_CONFIG_UNKNOWN",
                        &format!("unknown configuration key: {key}"),
                        span,
                    ));
                };
                match (id, value) {
                    (builtin_id::GETCONFIG, RuntimeConfigValue::Int(value)) => {
                        Ok(Value::Int(value))
                    }
                    (builtin_id::GETCONFIGS, RuntimeConfigValue::String(value)) => {
                        Ok(Value::String(value))
                    }
                    (builtin_id::GETCONFIG, RuntimeConfigValue::String(_)) => Err(self.fault(
                        "E_CONFIG_TYPE",
                        "string configuration values require GETCONFIGS",
                        span,
                    )),
                    (builtin_id::GETCONFIGS, RuntimeConfigValue::Int(_)) => Err(self.fault(
                        "E_CONFIG_TYPE",
                        "integer configuration values require GETCONFIG",
                        span,
                    )),
                    _ => unreachable!(),
                }
            }
            builtin_id::EXISTFUNCTION => {
                arity(1, 2)?;
                let Some(name) = dynamic_name_string(&args[0]) else {
                    return Ok(Value::Int(0));
                };
                let function = if args.get(1).is_some_and(|value| value.as_int() != 0) {
                    let folded = brera_core::invariant_uppercase(&name);
                    self.program
                        .functions
                        .iter()
                        .find(|function| {
                            function.callable
                                && !function.event
                                && brera_core::invariant_uppercase(
                                    if function.source_name.is_empty() {
                                        &function.name
                                    } else {
                                        &function.source_name
                                    },
                                ) == folded
                        })
                        .map(|function| function.id)
                } else {
                    self.dynamic_function_id(&name)
                };
                let result = self
                    .program
                    .function(function.unwrap_or(u32::MAX))
                    .filter(|function| !function.event)
                    .map_or(0, |function| match function.return_type {
                        None => 1,
                        Some(ValueType::Integer) => 2,
                        Some(ValueType::String) => 3,
                    });
                Ok(Value::Int(result))
            }
            builtin_id::EXISTMETH => {
                arity(1, 1)?;
                let name = self.program.project_config.function_name_key(&string(0));
                let result = self
                    .function_ids
                    .get(&name)
                    .and_then(|id| self.program.function(*id))
                    .filter(|function| {
                        !function.event
                            && function.return_type.is_some()
                            && function.parameters.iter().all(|parameter| {
                                parameter.default.is_some()
                                    && self
                                        .program
                                        .variable_layouts
                                        .get(parameter.target.variable as usize)
                                        .is_some_and(|layout| !layout.reference)
                            })
                    })
                    .map_or(0, |function| match function.return_type {
                        Some(ValueType::Integer) => 1,
                        Some(ValueType::String) => 2,
                        None => 0,
                    });
                Ok(Value::Int(result))
            }
            _ => Err(self.fault(
                "E_BUILTIN_UNIMPLEMENTED",
                &format!("{name} is not implemented by the VM"),
                span,
            )),
        }
    }
}
