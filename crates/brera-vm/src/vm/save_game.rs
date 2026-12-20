use super::*;

impl Vm {
    pub(in crate::vm) fn finish_save_chara(
        &mut self,
        name: String,
        description: String,
        slots: Vec<u32>,
        span: Span,
    ) -> Option<VmEvent> {
        for &slot in &slots {
            if let Err(event) = self.validate_character(i64::from(slot), span) {
                return Some(event);
            }
        }
        if let Err(error) = self.check_character_save_array_budget(&slots) {
            return Some(self.fault("E_SAVE_DATA", &error.to_string(), span));
        }
        match self.suspend_host_with(
            HostRequest::WriteDataFile {
                path: format!("dat/chara_{name}.dat"),
                file_type: 3,
                document: std::sync::Arc::new(self.character_document(description, &slots)),
                binary: true,
                compressed: self.binary_save_compressed(),
                utf8: true,
            },
            HostContinuation::SaveChara,
            span,
        ) {
            Ok(event) => Some(event),
            Err(fault) => Some(VmEvent::Fault { fault }),
        }
    }

    pub(in crate::vm) fn advance_save_game(&mut self) -> Option<VmEvent> {
        let stage = self.save_game.as_ref()?.stage;
        match stage {
            SaveGameStage::ReadSlots => {
                let count = self.program.project_config.save_data_count.max(0) as u32;
                let task = self.save_game.as_mut()?;
                let end = (task.page.saturating_add(1).saturating_mul(20)).min(count);
                let slot = if task.next_slot < end {
                    task.next_slot
                } else if !task.save
                    && matches!(
                        task.slots.get(count as usize),
                        None | Some(SaveSlot::Unloaded)
                    )
                {
                    task.next_slot = count;
                    99
                } else {
                    task.stage = SaveGameStage::Render;
                    return self.advance_save_game();
                };
                let remaining = if slot == 99 {
                    0
                } else {
                    end - task.next_slot - 1
                        + u32::from(
                            !task.save
                                && matches!(
                                    task.slots.get(count as usize),
                                    None | Some(SaveSlot::Unloaded)
                                ),
                        )
                };
                let span = task.span;
                match self.suspend_host_with(
                    HostRequest::ReadSaveHeader {
                        path: self.save_file_path(&format!("save{slot:02}.sav")),
                        scan_remaining: Some(remaining),
                    },
                    HostContinuation::SaveGameRead { slot },
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            SaveGameStage::Render => {
                let (save, page, slots) = {
                    let task = self.save_game.as_ref()?;
                    (task.save, task.page, task.slots.clone())
                };
                let count = self.program.project_config.save_data_count.max(0) as u32;
                let page_count = count.div_ceil(20).max(1);
                let page = page.min(page_count - 1);
                if let Some(task) = &mut self.save_game {
                    task.page = page;
                    task.stage = SaveGameStage::Select;
                }
                self.output.push(OutputOp::SingleLine {
                    text: if save {
                        "何番にセーブしますか？".into()
                    } else {
                        "何番をロードしますか？".into()
                    },
                });
                let mut choices = Vec::new();
                for other in 0..page {
                    let first = other * 20;
                    choices.push(Value::Int(i64::from(first)));
                    self.output.push(OutputOp::Button {
                        label: format!("[{first:2}] セーブデータ{first:2}～{:2}を表示", first + 19)
                            .into(),
                        value: Value::Int(i64::from(first)),
                    });
                    self.output.push(OutputOp::Newline);
                }
                let first = page * 20;
                for slot in first..(first + 20).min(count) {
                    let message = slots.get(slot as usize).map_or_else(
                        || "データがありません".into(),
                        |slot| match slot {
                            SaveSlot::Unloaded | SaveSlot::Missing => "データがありません".into(),
                            SaveSlot::Available { message, .. } => message.clone(),
                            SaveSlot::Error => "セーブデータを読み込めません".into(),
                        },
                    );
                    choices.push(Value::Int(i64::from(slot)));
                    self.output.push(OutputOp::Button {
                        label: format!("[{slot:2}] {message}").into(),
                        value: Value::Int(i64::from(slot)),
                    });
                    self.output.push(OutputOp::Newline);
                }
                for other in (page + 1)..page_count {
                    let first = other * 20;
                    choices.push(Value::Int(i64::from(first)));
                    self.output.push(OutputOp::Button {
                        label: format!(
                            "[{first:2}] セーブデータ{first:2}～{:2}を表示",
                            (first + 19).min(count.saturating_sub(1))
                        )
                        .into(),
                        value: Value::Int(i64::from(first)),
                    });
                    self.output.push(OutputOp::Newline);
                }
                if !save {
                    let message = slots.get(count as usize).map_or_else(
                        || "データがありません".into(),
                        |slot| match slot {
                            SaveSlot::Unloaded | SaveSlot::Missing => "データがありません".into(),
                            SaveSlot::Available { message, .. } => message.clone(),
                            SaveSlot::Error => "セーブデータを読み込めません".into(),
                        },
                    );
                    choices.push(Value::Int(99));
                    self.output.push(OutputOp::Button {
                        label: format!("[99] {message}").into(),
                        value: Value::Int(99),
                    });
                    self.output.push(OutputOp::Newline);
                }
                choices.push(Value::Int(100));
                self.output.push(OutputOp::Button {
                    label: "[100] 戻る".into(),
                    value: Value::Int(100),
                });
                self.output.push(OutputOp::Newline);
                Some(self.suspend_system_input(choices, "system:save-select"))
            }
            SaveGameStage::Select => {
                let selected = self.result;
                let (save, page, slots, opening, span) = {
                    let task = self.save_game.as_ref()?;
                    (
                        task.save,
                        task.page,
                        task.slots.clone(),
                        task.opening,
                        task.span,
                    )
                };
                let count = self.program.project_config.save_data_count.max(0) as u32;
                if selected == 100 {
                    self.save_game = None;
                    if opening {
                        self.default_title = Some(DefaultTitleStage::Render);
                        return self.advance_default_title();
                    }
                    return None;
                }
                if (0..i64::from(count)).contains(&selected) && selected as u32 / 20 != page {
                    if let Some(task) = &mut self.save_game {
                        task.page = selected as u32 / 20;
                        task.next_slot = task.page * 20;
                        task.stage = SaveGameStage::ReadSlots;
                    }
                    return self.advance_save_game();
                }
                let slot = u32::try_from(selected)
                    .ok()
                    .filter(|slot| *slot < count || (!save && *slot == 99));
                let Some(slot) = slot else {
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Render;
                    }
                    return self.advance_save_game();
                };
                let index = if slot == 99 { count } else { slot } as usize;
                let state = slots.get(index).unwrap_or(&SaveSlot::Unloaded);
                if matches!(state, SaveSlot::Unloaded) {
                    if let Some(task) = &mut self.save_game {
                        task.next_slot = if slot == 99 { count } else { slot };
                        task.stage = SaveGameStage::ReadSlots;
                    }
                    return self.advance_save_game();
                }
                if matches!(state, SaveSlot::Error) {
                    self.output.push(OutputOp::SingleLine {
                        text: "セーブデータを読み込めません".into(),
                    });
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Render;
                    }
                    return self.advance_save_game();
                }
                if !save {
                    if !matches!(state, SaveSlot::Available { status: 0, .. }) {
                        self.output.push(OutputOp::SingleLine {
                            text: "データがありません".into(),
                        });
                        if let Some(task) = &mut self.save_game {
                            task.stage = SaveGameStage::Render;
                        }
                        return self.advance_save_game();
                    }
                    if let Some(task) = &mut self.save_game {
                        task.selected = Some(slot);
                    }
                    return match self.suspend_host_with(
                        HostRequest::ReadSaveData {
                            path: self.save_file_path(&format!("save{slot:02}.sav")),
                        },
                        HostContinuation::SaveGameRead { slot },
                        span,
                    ) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    };
                }
                if let Some(task) = &mut self.save_game {
                    task.selected = Some(slot);
                }
                if matches!(state, SaveSlot::Available { .. }) {
                    self.output.push(OutputOp::SingleLine {
                        text: "既にデータが存在します。上書きしますか？".into(),
                    });
                    for (value, label) in [(0, "[0] はい"), (1, "[1] いいえ")] {
                        self.output.push(OutputOp::Button {
                            label: label.into(),
                            value: Value::Int(value),
                        });
                        self.output.push(OutputOp::Newline);
                    }
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Overwrite;
                    }
                    Some(self.suspend_system_input(
                        vec![Value::Int(0), Value::Int(1)],
                        "system:save-overwrite",
                    ))
                } else {
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Clock;
                    }
                    self.advance_save_game()
                }
            }
            SaveGameStage::Overwrite => match self.result {
                0 => {
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Clock;
                    }
                    self.advance_save_game()
                }
                1 => {
                    if let Some(task) = &mut self.save_game {
                        task.stage = SaveGameStage::Render;
                        task.selected = None;
                    }
                    self.advance_save_game()
                }
                _ => Some(self.suspend_system_input(
                    vec![Value::Int(0), Value::Int(1)],
                    "system:save-overwrite",
                )),
            },
            SaveGameStage::Clock => {
                let span = self.save_game.as_ref()?.span;
                match self.suspend_host_with(
                    HostRequest::Clock,
                    HostContinuation::SaveGameClock,
                    span,
                ) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
            SaveGameStage::SaveInfo => {
                let task = self.save_game.as_ref()?;
                if self.call_stack.len() > task.caller_depth
                    || self.host_wait.is_some()
                    || !self.pending_expressions.is_empty()
                {
                    return None;
                }
                if let Some(begin) = self.pending_begin.take() {
                    self.save_game = None;
                    return self.apply_begin(begin);
                }
                if let Some(task) = &mut self.save_game {
                    task.stage = SaveGameStage::Write;
                }
                self.advance_save_game()
            }
            SaveGameStage::Write => {
                let task = self.save_game.as_ref()?;
                let slot = task.selected?;
                let span = task.span;
                let description = self.string_variable("SAVEDATA_TEXT");
                let document = match self.save_document(description) {
                    Ok(document) => document,
                    Err(error) => {
                        return Some(VmEvent::Fault {
                            fault: self.runtime_fault("E_SAVE_DATA", &error.to_string(), span),
                        });
                    }
                };
                let request = HostRequest::WriteSaveData {
                    path: self.save_file_path(&format!("save{slot:02}.sav")),
                    document: std::sync::Arc::new(document),
                    binary: self.program.project_config.system_save_in_binary,
                    compressed: self.binary_save_compressed(),
                    utf8: self.text_save_uses_utf8(),
                };
                match self.suspend_host_with(request, HostContinuation::SaveGameWrite, span) {
                    Ok(event) => Some(event),
                    Err(fault) => Some(VmEvent::Fault { fault }),
                }
            }
        }
    }
}
impl Vm {
    pub(in crate::vm) fn string_results_capacity(
        &self,
        output: Option<VariableId>,
        span: Span,
    ) -> Result<usize, RuntimeFault> {
        self.string_results_target(output, span)
            .map(|(_, capacity)| capacity)
    }

    pub(in crate::vm) fn string_results_target(
        &self,
        output: Option<VariableId>,
        span: Span,
    ) -> Result<(VariableId, usize), RuntimeFault> {
        let variable = output.or_else(|| self.resolve_variable("RESULTS"));
        let Some(variable) = variable.and_then(|variable| self.resolve_reference(variable)) else {
            return Err(self.runtime_fault(
                "E_STRING_RESULTS_OUTPUT",
                "string output storage is unavailable",
                span,
            ));
        };
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.runtime_fault(
                "E_STRING_RESULTS_OUTPUT",
                "RESULTS has an invalid variable layout",
                span,
            ));
        };
        if layout.value_type != ValueType::String
            || layout.character
            || layout.constant
            || layout.dimensions.len() != 1
        {
            return Err(self.runtime_fault(
                "E_STRING_RESULTS_OUTPUT",
                "RESULTS must be a mutable one-dimensional string array",
                span,
            ));
        }
        Ok((variable, layout.dimensions[0] as usize))
    }

    pub(in crate::vm) fn schedule_post_load(&mut self, span: Span) -> Result<(), RuntimeFault> {
        self.save_game = None;
        self.train_control = super::TrainControl::default();
        self.train_task = None;
        self.ablup_task = None;
        let mut stages = Vec::new();
        if let Some(function) = self.function_ids.get("SYSTEM_LOADEND").copied() {
            stages.push(vec![function]);
        }
        if let Some(function) = self.function_ids.get("EVENTLOAD").copied() {
            stages.push(
                self.program
                    .dispatch_chains
                    .get(function as usize)
                    .filter(|chain| !chain.is_empty())
                    .cloned()
                    .unwrap_or_else(|| vec![function]),
            );
        }
        let mut queue = stages
            .into_iter()
            .filter(|stage| !stage.is_empty())
            .reduce(|mut queue, stage| {
                queue.push(DISPATCH_STAGE);
                queue.extend(stage);
                queue
            })
            .unwrap_or_default();
        self.system_phase = if queue.is_empty() {
            RuntimePhase::Shop
        } else {
            RuntimePhase::Loading
        };
        self.shop_task = Some(shop::ShopTask {
            stage: if queue.is_empty() {
                ShopStage::ShowShop
            } else {
                ShopStage::WaitPostLoad
            },
            auto_save: false,
            span,
        });
        self.call_stack.clear();
        self.pending_expressions.clear();
        self.pending_begin = None;
        self.data.reference_bindings.clear();
        self.data.reference_storage_bindings.clear();
        self.data.reference_storages.clear();
        self.set_current_function(None);
        self.pc = 0;
        let Some(first) = queue.first().copied() else {
            self.halted = false;
            return Ok(());
        };
        queue.remove(0);
        let Some(target) = self.program.function(first).cloned() else {
            return Err(self.runtime_fault(
                "E_LOADDATA_EVENT",
                "post-load function is invalid",
                span,
            ));
        };
        if self.frame_has_suspending_initializer(first) {
            let initialization = FrameInitializationCall::Dispatch {
                function: first,
                caller_function: None,
                frame_state: Vec::new(),
                temporary_state: Vec::new(),
                return_pc: 0,
                event_dispatch: true,
                event_single: target.event_single,
                dispatch_remaining: queue.clone(),
                dispatch_terminal: false,
                expression_return_type: None,
            };
            match self.reset_frame_variables_for_call(first, initialization) {
                Ok(Some(VmEvent::Fault { fault })) => return Err(fault),
                Ok(Some(_)) => {
                    self.halted = false;
                    return Ok(());
                }
                Ok(None) => {}
                Err(event) => {
                    return Err(match event {
                        VmEvent::Fault { fault } => fault,
                        _ => self.runtime_fault(
                            "E_LOADDATA_EVENT",
                            "post-load function setup suspended",
                            span,
                        ),
                    });
                }
            }
        } else {
            self.reset_frame_variables(Some(first))
                .map_err(|event| match event {
                    VmEvent::Fault { fault } => fault,
                    _ => self.runtime_fault(
                        "E_LOADDATA_EVENT",
                        "post-load function setup suspended",
                        span,
                    ),
                })?;
        }
        self.call_stack.push(CallFrame {
            return_pc: 0,
            function: None,
            frame_state: Vec::new(),
            temporary_state: Vec::new(),
            tail_reference_sources: Vec::new(),
            event_dispatch: true,
            event_single: target.event_single,
            dispatch_remaining: queue,
            dispatch_terminal: false,
            expression_return_type: None,
        });
        self.set_current_function(Some(first));
        self.pc = target.entry;
        self.halted = false;
        Ok(())
    }
}
