use super::host_contract;
use super::persistence::LoadDocumentState;
use super::*;

impl Vm {
    pub fn pending_host_request(&self, id: u64) -> Option<&HostRequest> {
        self.host_wait
            .as_ref()
            .filter(|wait| wait.id == id)
            .map(|wait| &wait.request)
    }

    pub fn resume_host(&mut self, id: u64, response: HostResponse) -> Result<(), RuntimeFault> {
        if self.halted {
            return Err(self.runtime_fault("E_HOST_STATE", "VM is halted", Span::default()));
        }
        let Some(wait) = self.host_wait.take() else {
            return Err(self.runtime_fault(
                "E_HOST_STATE",
                "VM is not waiting for a host response",
                Span::default(),
            ));
        };
        if wait.id != id {
            self.host_wait = Some(wait);
            return Err(self.runtime_fault(
                "E_HOST_GENERATION",
                "stale host response generation",
                Span::default(),
            ));
        }
        if !host_contract::is_valid(&wait.request, &wait.continuation) {
            let span = wait.span;
            self.host_wait = Some(wait);
            return Err(self.runtime_fault(
                "E_HOST_STATE",
                "host request and continuation contract mismatch",
                span,
            ));
        }
        let result = (|| {
            match wait.continuation.clone() {
                HostContinuation::Result => match response {
                    HostResponse::Unit => self.store_host_result(1, String::new()),
                    HostResponse::Integer { value } => self.store_host_result(value, String::new()),
                    HostResponse::Integers { values } => self.store_host_results(&values),
                    HostResponse::Text { value } => self.store_host_result(0, value),
                    HostResponse::File { data: None } => self.store_host_result(0, String::new()),
                    HostResponse::File { data: Some(data) } => {
                        let result = String::from_utf8_lossy(&data).into_owned();
                        self.store_host_result(data.len() as i64, result);
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    HostResponse::SaveData { .. }
                    | HostResponse::SpriteCreated { .. }
                    | HostResponse::Clock { .. }
                    | HostResponse::Paths { .. }
                    | HostResponse::HtmlLayout { .. }
                    | HostResponse::AsyncTask { .. } => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "unexpected structured host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::TextBox => match response {
                    HostResponse::Unit | HostResponse::Integer { .. } => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_TEXTBOX_HOST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "text box command expected an integer or empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::SaveData => match response {
                    HostResponse::Unit => {}
                    HostResponse::Error { message } => {
                        self.output.push(OutputOp::Text {
                            text: format!("[error] SAVEDATA failed: {message}").into(),
                        });
                        self.output.push(OutputOp::Newline);
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SAVEDATA expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::DeleteData => match response {
                    HostResponse::Unit => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "DELDATA expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::LoadData { slot } => match response {
                    HostResponse::SaveData {
                        document: Some(document),
                    } => {
                        self.load_document(slot, &document).map_err(|error| {
                            self.runtime_fault("E_LOADDATA_FORMAT", &error.to_string(), wait.span)
                        })?;
                        if self.system_phase == RuntimePhase::Title {
                            self.default_title = None;
                        }
                        self.schedule_post_load(wait.span)?;
                    }
                    HostResponse::SaveData { document: None } => {
                        return Err(self.runtime_fault(
                            "E_LOADDATA_MISSING",
                            "save slot does not exist",
                            wait.span,
                        ));
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "LOADDATA expected a save document response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::LoadGlobal => match response {
                    HostResponse::SaveData {
                        document: Some(document),
                    } => {
                        let (status, _) = self.check_save_document(&document);
                        if status == 0 {
                            let tables = self
                                .validate_extended_entries(
                                    &document.variables,
                                    super::persistence::ExtendedSaveScope::Global,
                                )
                                .and_then(|tables| {
                                    self.validate_global_entries(&document.variables)
                                        .map(|()| tables)
                                });
                            let loaded = if let Ok(mut tables) = tables {
                                let backup = LoadDocumentState::capture(self, false);
                                if self.reset_global_variables_for_load().is_err() {
                                    backup.restore(self);
                                    false
                                } else {
                                    let legacy_text = document.legacy_text;
                                    if let Err(_error) =
                                        document.variables.iter().try_for_each(|entry| {
                                            self.load_global_entry_with_text_overlay(
                                                entry,
                                                legacy_text,
                                                &mut tables,
                                            )
                                        })
                                    {
                                        backup.restore(self);
                                        false
                                    } else {
                                        true
                                    }
                                }
                            } else {
                                false
                            };
                            self.set_named_internal("RESULT", Value::Int(i64::from(loaded)));
                        } else {
                            self.set_named_internal("RESULT", Value::Int(0));
                        }
                    }
                    HostResponse::SaveData { document: None } | HostResponse::Error { .. } => {
                        self.set_named_internal("RESULT", Value::Int(0));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "LOADGLOBAL expected a global save document response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::SaveGlobal => match response {
                    HostResponse::Unit => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SAVEGLOBAL expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::GetTime => match response {
                    HostResponse::Clock { packed, text, .. } => {
                        self.set_named_internal("RESULT", Value::Int(packed));
                        self.set_named_internal("RESULTS", Value::String(text));
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "GETTIME expected a clock response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::LoadChara => match response {
                    HostResponse::SaveData {
                        document: Some(document),
                    } => {
                        let (status, _) = self.check_save_document(&document);
                        if status == 0 {
                            let policy =
                                self.character_load_policy(&document.user_character_variables);
                            let loaded = self
                                .ensure_character_capacity(document.characters.len(), wait.span)
                                .is_ok()
                                && document.characters.iter().all(|entries| {
                                    self.validate_character_entries(entries, &policy).is_ok()
                                });
                            if loaded {
                                for entries in &document.characters {
                                    let slot = self.data.character_count;
                                    self.data.character_count += 1;
                                    for entry in entries {
                                        self.load_character_entry(entry, slot, &policy);
                                    }
                                }
                            }
                            self.set_named_internal("RESULT", Value::Int(i64::from(loaded)));
                        } else {
                            self.set_named_internal("RESULT", Value::Int(0));
                        }
                    }
                    HostResponse::SaveData { document: None } | HostResponse::Error { .. } => {
                        self.set_named_internal("RESULT", Value::Int(0));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "LOADCHARA expected a character save document response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::SaveChara => match response {
                    HostResponse::Unit => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SAVECHARA expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionLoadText => {
                    let value = match response {
                        HostResponse::File { data: Some(data) } => decode_text_file(&data)
                            .map(|value| value.replace('\r', ""))
                            .unwrap_or_default(),
                        HostResponse::File { data: None } | HostResponse::Error { .. } => {
                            String::new()
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "LOADTEXT expected a file response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                }
                HostContinuation::ExpressionSaveText => {
                    let value = match response {
                        HostResponse::Unit => 1,
                        HostResponse::Error { .. } => 0,
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "SAVETEXT expected an empty host response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                }
                HostContinuation::ExpressionOutputLog => {
                    if !matches!(response, HostResponse::Unit | HostResponse::Error { .. }) {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "OUTPUTLOG expected an empty host response",
                            wait.span,
                        ));
                    }
                    self.push_expression_host_or_fault(Value::Int(1), wait.span)?;
                }
                HostContinuation::ExpressionGetTime
                | HostContinuation::ExpressionGetTimes
                | HostContinuation::ExpressionGetSecond
                | HostContinuation::ExpressionGetMillisecond => {
                    let (packed, text, milliseconds) = match response {
                        HostResponse::Clock {
                            packed,
                            text,
                            milliseconds,
                        } => (packed, text, milliseconds),
                        HostResponse::Error { message } => {
                            return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "time builtin expected a clock response",
                                wait.span,
                            ));
                        }
                    };
                    let value = match &wait.continuation {
                        HostContinuation::ExpressionGetTime => Value::Int(packed),
                        HostContinuation::ExpressionGetTimes => Value::String(text),
                        HostContinuation::ExpressionGetSecond => Value::Int(milliseconds / 1_000),
                        HostContinuation::ExpressionGetMillisecond => Value::Int(milliseconds),
                        _ => unreachable!(),
                    };
                    self.push_expression_host_or_fault(value, wait.span)?;
                }
                HostContinuation::ExpressionMemoryUsage => match response {
                    HostResponse::Integer { value } if value >= 0 => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "GETMEMORYUSAGE expected non-negative resident bytes",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionGetDisplayLine => match response {
                    HostResponse::Text { value } => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "GETDISPLAYLINE expected a text response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionHtmlString => match response {
                    HostResponse::Text { value } => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "HTML console builtin expected a text response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionHtmlLayoutInteger => match response {
                    HostResponse::HtmlLayout { integer, .. } => {
                        self.push_expression_host_or_fault(Value::Int(integer), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HTML_LAYOUT", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "HTML layout builtin expected a layout response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionHtmlSubstring => match response {
                    HostResponse::HtmlLayout { strings, .. } => {
                        if strings.len() != 2 {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "HTML_SUBSTRING expected exactly two layout strings",
                                wait.span,
                            ));
                        }
                        self.write_string_results(&strings, None, wait.span)?;
                        self.push_expression_host_or_fault(
                            Value::String(strings[0].clone()),
                            wait.span,
                        )?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HTML_LAYOUT", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "HTML_SUBSTRING expected a layout response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionLineString => match response {
                    HostResponse::Text { value } => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "GETLINESTR expected a text host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionClientSize => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "client size builtin expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionActiveState => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(
                            Value::Int(i64::from(value != 0)),
                            wait.span,
                        )?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "ISACTIVE expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionKeyState => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(
                            Value::Int(i64::from(value != 0)),
                            wait.span,
                        )?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "key state builtin expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionMousePosition => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "mouse position builtin expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionHoveredButton => match response {
                    HostResponse::Text { value } => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "MOUSEB expected a text response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionTextBox { string } => match response {
                    HostResponse::Text { value } if string => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Integer { value } if !string => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_TEXTBOX_HOST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "text box builtin received the wrong host response type",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionTextBoxPosition => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_TEXTBOX_HOST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "text box position builtin expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionFontAvailable => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(
                            Value::Int(i64::from(value != 0)),
                            wait.span,
                        )?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "CHKFONT expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionDataTableRowId => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "DT_ROW_ADD expected an integer TimePoint response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionDataTableRowAdd {
                    table,
                    values,
                    generation,
                } => match response {
                    HostResponse::Integer { value: id } => {
                        let allocation_limit = self.data_table_allocation_limit(&table, generation);
                        let key = generation
                            .or_else(|| self.data.data_table_generations.get(&table).copied());
                        let mut allocation_bytes = self.take_data_table_allocation(&table, key);
                        let result = self
                            .data_table_for_generation_mut(&table, generation)
                            .expect("DataTable exists while its row add is suspended")
                            .add_validated_row_at_era_with_limit_cached(
                                id,
                                &values,
                                allocation_limit,
                                &mut allocation_bytes,
                            );
                        if let Some(bytes) = allocation_bytes {
                            self.retain_data_table_allocation(table, key, bytes);
                        }
                        let value = match result {
                            Ok(value) => value,
                            Err(error) => {
                                let VmEvent::Fault { fault } =
                                    self.data_table_fault("DT_ROW_ADD", error, wait.span)
                                else {
                                    unreachable!("DataTable errors always produce faults")
                                };
                                return Err(fault);
                            }
                        };
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "DT_ROW_ADD expected an integer TimePoint response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionSpriteCreated
                | HostContinuation::ExpressionSpriteCreatedCapture => {
                    let capture = matches!(
                        wait.continuation,
                        HostContinuation::ExpressionSpriteCreatedCapture
                    );
                    match response {
                        HostResponse::Integer { value } => {
                            self.push_expression_host_or_fault(
                                Value::Int(i64::from(value != 0)),
                                wait.span,
                            )?;
                            if capture {
                                self.pending_sprite_generation =
                                    Some(u64::try_from(value).unwrap_or(0));
                            }
                        }
                        HostResponse::SpriteCreated { value, generation } => {
                            self.push_expression_host_or_fault(
                                Value::Int(i64::from(value != 0)),
                                wait.span,
                            )?;
                            if capture {
                                self.pending_sprite_generation = Some(generation);
                            }
                        }
                        HostResponse::Error { message } => {
                            return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "SPRITECREATED expected an integer response",
                                wait.span,
                            ));
                        }
                    }
                }
                HostContinuation::ExpressionSpriteState => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "sprite state builtin expected an integer response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionGraphics => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                    }
                    HostResponse::Integers { values } if !values.is_empty() => {
                        self.store_host_results(&values);
                        self.push_expression_host_or_fault(Value::Int(values[0]), wait.span)?;
                    }
                    HostResponse::Text { value } => {
                        self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                        "E_HOST_RESPONSE",
                        "graphics builtin expected an integer, integer vector, or text response",
                        wait.span,
                    ));
                    }
                },
                HostContinuation::ExpressionStatementGraphics => match response {
                    HostResponse::Unit => {
                        self.store_host_result(1, String::new());
                        self.push_expression_host_or_fault(Value::Empty, wait.span)?;
                    }
                    HostResponse::Integer { value } => {
                        self.store_host_result(value, String::new());
                        self.push_expression_host_or_fault(Value::Empty, wait.span)?;
                    }
                    HostResponse::Integers { values } if !values.is_empty() => {
                        self.store_host_results(&values);
                        self.push_expression_host_or_fault(Value::Empty, wait.span)?;
                    }
                    HostResponse::Text { value } => {
                        self.store_host_result(0, value);
                        self.push_expression_host_or_fault(Value::Empty, wait.span)?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "graphics statement expected an integer, integer vector, or text response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::Audio => match response {
                    HostResponse::Unit | HostResponse::Integer { .. } => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_AUDIO_HOST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "audio command expected an integer or empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::UpdateCheck => match response {
                    HostResponse::Integer {
                        value: value @ 0..=5,
                    } => {
                        self.store_host_result(value, String::new());
                    }
                    HostResponse::Error { .. } => self.store_host_result(3, String::new()),
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "UPDATECHECK expected a status integer from 0 through 5",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::SaveGameRead { slot } => {
                    let Some(task) = self.save_game.as_ref() else {
                        return Err(self.runtime_fault(
                            "E_SAVEGAME_STATE",
                            "save/load menu state is missing",
                            wait.span,
                        ));
                    };
                    let count = self.program.project_config.save_data_count.max(0) as u32;
                    let is_load = match &wait.request {
                        HostRequest::ReadSaveData { .. }
                            if !task.save
                                && task.stage == SaveGameStage::Select
                                && task.selected == Some(slot)
                                && (slot < count || slot == 99) =>
                        {
                            true
                        }
                        HostRequest::ReadSaveHeader { .. }
                            if task.stage == SaveGameStage::ReadSlots
                                && task.selected.is_none()
                                && (task.next_slot < count
                                    || (!task.save && task.next_slot == count))
                                && slot
                                    == if task.next_slot < count {
                                        task.next_slot
                                    } else {
                                        99
                                    } =>
                        {
                            false
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_SAVEGAME_STATE",
                                "save/load request does not match menu state",
                                wait.span,
                            ));
                        }
                    };
                    if is_load {
                        match response {
                            HostResponse::SaveData {
                                document: Some(document),
                            } if self.check_save_document(&document).0 == 0 => {
                                match self.load_document(i64::from(slot), &document) {
                                    Ok(()) => self.schedule_post_load(wait.span)?,
                                    Err(error) => {
                                        self.output.push(OutputOp::SingleLine {
                                            text: format!("セーブデータを読み込めません: {error}")
                                                .into(),
                                        });
                                        if let Some(task) = &mut self.save_game {
                                            task.selected = None;
                                            task.stage = SaveGameStage::Render;
                                        }
                                    }
                                }
                            }
                            HostResponse::SaveData { .. } | HostResponse::Error { .. } => {
                                self.output.push(OutputOp::SingleLine {
                                    text: "セーブデータを読み込めません".into(),
                                });
                                if let Some(task) = &mut self.save_game {
                                    task.selected = None;
                                    task.stage = SaveGameStage::Render;
                                }
                            }
                            _ => {
                                return Err(self.runtime_fault(
                                    "E_HOST_RESPONSE",
                                    "SAVEGAME/LOADGAME expected a save document response",
                                    wait.span,
                                ));
                            }
                        }
                    } else {
                        let state = match response {
                            HostResponse::SaveData {
                                document: Some(document),
                            } => {
                                let (status, message) = self.check_save_document(&document);
                                SaveSlot::Available { status, message }
                            }
                            HostResponse::SaveData { document: None } => SaveSlot::Missing,
                            HostResponse::Error { .. } => SaveSlot::Error,
                            _ => {
                                return Err(self.runtime_fault(
                                    "E_HOST_RESPONSE",
                                    "SAVEGAME/LOADGAME expected a save document response",
                                    wait.span,
                                ));
                            }
                        };
                        let task = self.save_game.as_mut().unwrap();
                        let index = if slot == 99 { count } else { slot } as usize;
                        if task.slots.len() <= index {
                            task.slots.resize(index + 1, SaveSlot::Unloaded);
                        }
                        task.slots[index] = state;
                        task.next_slot += 1;
                    }
                }
                HostContinuation::SaveGameClock => match response {
                    HostResponse::Clock { text, .. } => {
                        self.set_named_internal("SAVEDATA_TEXT", Value::String(format!("{text} ")));
                        let caller_depth =
                            self.save_game.as_ref().map_or(0, |task| task.caller_depth);
                        if let Some(function) = self.function_ids.get("SAVEINFO").copied() {
                            if let Some(task) = &mut self.save_game {
                                task.stage = SaveGameStage::SaveInfo;
                            }
                            if let Some(event) = self.start_call(
                                function,
                                std::sync::Arc::from([]),
                                false,
                                wait.span,
                            ) {
                                if let VmEvent::Fault { fault } = event {
                                    return Err(fault);
                                }
                            } else if self.call_stack.len() <= caller_depth
                                && let Some(task) = &mut self.save_game
                            {
                                task.stage = SaveGameStage::Write;
                            }
                        } else if let Some(task) = &mut self.save_game {
                            task.stage = SaveGameStage::Write;
                        }
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_SAVEGAME_CLOCK", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SAVEGAME expected a clock response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::SaveGameWrite => match response {
                    HostResponse::Unit => self.save_game = None,
                    HostResponse::Error { message } => {
                        self.output.extend([
                            OutputOp::Text {
                                text: format!("[error] SAVEGAME failed: {message}").into(),
                            },
                            OutputOp::Newline,
                        ]);
                        self.save_game = None;
                        self.suspend_input(InputWait::plain(InputKind::EnterKey, true));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SAVEGAME expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ShopAutoSaveClock => match response {
                    HostResponse::Clock { text, .. } => {
                        self.set_named_internal("SAVEDATA_TEXT", Value::String(format!("{text} ")));
                        if let Some(task) = &mut self.shop_task {
                            task.stage = shop::ShopStage::AutoSaveSaveInfo;
                        }
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault(
                            "E_SHOP_AUTOSAVE_CLOCK",
                            &message,
                            wait.span,
                        ));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SHOP autosave expected a clock response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ShopAutoSaveWrite => match response {
                    HostResponse::Unit => {
                        if let Some(task) = &mut self.shop_task {
                            task.stage = shop::ShopStage::ShowShop;
                        }
                    }
                    HostResponse::Error { message } => {
                        self.output.extend([
                            OutputOp::Text {
                                text: format!("[error] SAVEGAME failed: {message}").into(),
                            },
                            OutputOp::Newline,
                        ]);
                        if let Some(task) = &mut self.shop_task {
                            task.stage = shop::ShopStage::ShowShop;
                        }
                        self.suspend_input(InputWait::plain(InputKind::EnterKey, true));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "SHOP autosave expected an empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::BackgroundImage => match response {
                    HostResponse::Unit | HostResponse::Integer { .. } => {}
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_BACKGROUND_HOST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "background image command expected an integer or empty host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionFileExists => match response {
                    HostResponse::Integer { value } => {
                        self.push_expression_host_or_fault(
                            Value::Int(i64::from(value != 0)),
                            wait.span,
                        )?;
                    }
                    HostResponse::Error { message } => {
                        return Err(self.runtime_fault("E_HOST_REQUEST", &message, wait.span));
                    }
                    _ => {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "file-existence builtin expected an integer host response",
                            wait.span,
                        ));
                    }
                },
                HostContinuation::ExpressionFindCharaData { pattern } => self.resume_find_data(
                    response,
                    wait.span,
                    &pattern,
                    "chara_",
                    "FIND_CHARADATA",
                )?,
                HostContinuation::ExpressionFindVarData { pattern } => {
                    self.resume_find_data(response, wait.span, &pattern, "var_", "FIND_VARDATA")?
                }
                HostContinuation::ExpressionEnumFilesExists => {
                    let exists = match response {
                        HostResponse::Integer { value } => value != 0,
                        HostResponse::Error { .. } => false,
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "ENUMFILES expected a directory-existence response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::Int(i64::from(exists)), wait.span)?;
                }
                HostContinuation::ExpressionEnumFiles { pattern, output } => {
                    let value = match response {
                        HostResponse::Paths { paths, found } if found => {
                            let capacity = match self.string_results_capacity(output, wait.span) {
                                Ok(capacity) => capacity,
                                Err(fault) => {
                                    return Err(fault);
                                }
                            };
                            let mut names = Vec::with_capacity(capacity.min(paths.len()));
                            for path in paths.iter().filter(|path| {
                                path.rsplit(['/', '\\']).next().is_some_and(|name| {
                                    wildcard_match_ignore_ascii_case(&pattern, name)
                                })
                            }) {
                                if names.len() == capacity {
                                    break;
                                }
                                names.push(path.replace('/', "\\"));
                            }
                            match self.write_string_results(&names, output, wait.span) {
                                Ok(written) => written as i64,
                                Err(fault) => {
                                    return Err(fault);
                                }
                            }
                        }
                        HostResponse::Paths { found: false, .. } | HostResponse::Error { .. } => -1,
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "ENUMFILES expected a path list response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                }
                HostContinuation::ExpressionCheckData => {
                    let (status, message) = match response {
                        HostResponse::SaveData {
                            document: Some(document),
                        } => self.check_save_document(&document),
                        HostResponse::SaveData { document: None } => (1, "----".into()),
                        HostResponse::Error { .. } => {
                            (4, "読み込み中にエラーが発生しました".into())
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "CHKDATA expected a save document response",
                                wait.span,
                            ));
                        }
                    };
                    self.set_named_internal("RESULTS", Value::String(message));
                    self.push_expression_host_or_fault(Value::Int(status), wait.span)?;
                }
                HostContinuation::ExpressionAsyncInteger { ready } => {
                    let value = match response {
                        HostResponse::Integer { value } => {
                            if ready {
                                i64::from(value >= 2)
                            } else {
                                value
                            }
                        }
                        HostResponse::Error { message } => {
                            return Err(self.runtime_fault("E_ASYNC_HOST", &message, wait.span));
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "async operation expected an integer response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                }
                HostContinuation::ExpressionAsyncString => {
                    let value = match response {
                        HostResponse::Text { value } => value,
                        HostResponse::Error { message } => {
                            return Err(self.runtime_fault("E_ASYNC_HOST", &message, wait.span));
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "async operation expected a text response",
                                wait.span,
                            ));
                        }
                    };
                    self.set_named_internal("RESULTS", Value::String(value.clone()));
                    self.push_expression_host_or_fault(Value::String(value), wait.span)?;
                }
                HostContinuation::ExpressionAsyncWait { string } => {
                    let HostResponse::AsyncTask {
                        status,
                        value,
                        error,
                        timed_out,
                    } = response
                    else {
                        return Err(self.runtime_fault(
                            "E_HOST_RESPONSE",
                            "ASYNCWAIT expected a task response",
                            wait.span,
                        ));
                    };
                    let value = if timed_out || status != 2 {
                        if string {
                            Value::String(String::new())
                        } else {
                            Value::Int(0)
                        }
                    } else {
                        match (string, value) {
                            (true, Some(Value::Text(value))) => Value::Text(value),
                            (false, Some(Value::Int(value))) => Value::Int(value),
                            _ => {
                                return Err(self.runtime_fault(
                                    "E_ASYNC_RESULT_TYPE",
                                    "async task result type does not match the wait builtin",
                                    wait.span,
                                ));
                            }
                        }
                    };
                    self.set_named_indexed("RESULT", 1, Value::Int(i64::from(timed_out)));
                    self.set_named_indexed("RESULT", 2, Value::Int(i64::from(status)));
                    self.set_named_internal("RESULTS", Value::String(error.unwrap_or_default()));
                    self.push_expression_host_or_fault(value, wait.span)?;
                }
                HostContinuation::ExpressionSharedMemory => {
                    let value = match response {
                        HostResponse::Integer { value } => value,
                        HostResponse::Error { message } => {
                            return Err(self.runtime_fault("E_ASYNCMEM_HOST", &message, wait.span));
                        }
                        _ => {
                            return Err(self.runtime_fault(
                                "E_HOST_RESPONSE",
                                "async memory operation expected an integer response",
                                wait.span,
                            ));
                        }
                    };
                    self.push_expression_host_or_fault(Value::Int(value), wait.span)?;
                }
            }
            Ok(())
        })();
        if result.as_ref().is_err_and(|fault| {
            matches!(
                fault.code.as_str(),
                "E_HOST_RESPONSE" | "E_ASYNC_RESULT_TYPE"
            )
        }) {
            self.host_wait = Some(wait);
        } else {
            self.pending_event = self.pending_event.take().filter(|event| {
                !matches!(event, VmEvent::HostRequest { id: pending_id, .. } if *pending_id == id)
            });
            if result.is_err() {
                for pending in std::mem::take(&mut self.pending_expressions)
                    .into_iter()
                    .rev()
                {
                    if let PendingExpression::Values { continuation, .. } = pending
                        && let ExpressionContinuation::FrameInitializer { mut call, .. } =
                            *continuation
                    {
                        self.restore_temporary_state(call.take_temporary_state());
                    }
                }
                self.pending_expressions.clear();
                self.host_wait = None;
                self.halted = true;
            }
        }
        self.prune_data_table_row_captures();
        self.prune_retired_receivers();
        result
    }
}
