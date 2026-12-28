use super::*;

impl Vm {
    pub(super) fn string_case(
        &self,
        dispatch: &brera_model::SelectDispatchInstruction,
        selected: &str,
    ) -> Option<u32> {
        dispatch
            .strings
            .binary_search_by(|case| {
                self.dynamic_strings
                    .get(case.value)
                    .unwrap_or_default()
                    .cmp(selected)
            })
            .ok()
            .map(|i| dispatch.strings[i].target)
    }

    fn integer_return(
        &mut self,
        code: &ExprCode,
        span: Span,
        _function_value: bool,
    ) -> Option<Result<i64, VmEvent>> {
        #[cfg(target_arch = "wasm32")]
        if _function_value
            && self.jit.enabled
            && (code.len() >= 8 || code.iter().any(|op| matches!(op, ExprOp::Function(_))))
            && let Some(value) = self.compiled_return()
        {
            return Some(Ok(value));
        }
        self.eval_simple_integer_expression(code, span)
    }

    fn simple_text_return(
        &mut self,
        code: &ExprCode,
        span: Span,
    ) -> Option<Result<Value, VmEvent>> {
        if let [ExprOp::Builtin(call)] = code.as_slice()
            && call.builtin == builtin_id::TOSTR
            && let [arg] = call.arguments.as_slice()
        {
            let number = self.single_integer(arg)?;
            return Some(self.eval_builtin(call.builtin, &[Value::Int(number)], span));
        }
        let value @ Value::Text(_) = self.single_value(code)? else {
            return None;
        };
        Some(Ok(value))
    }

    fn borrowed_call(
        &mut self,
        call: &FunctionExpr,
        span: Span,
        pending: impl FnOnce(ExpressionMachine) -> PendingExpression,
    ) -> Option<VmEvent> {
        // Suspended frames serialize the consumed opcode as Int(0).
        let mut machine =
            self.expression_machine(ExprCode::from_buf([ExprOp::Int(0)]), span, false);
        machine.frames[0].pc = 1;
        let progress = match self.prepare_expression_call(&mut machine, call, span) {
            Err(event) => return Some(event),
            Ok(None) => return self.continue_expression(pending(machine)),
            Ok(Some(progress)) => progress,
        };
        #[cfg(target_arch = "wasm32")]
        if self.jit.enabled
            && let ExpressionProgress::Call {
                function,
                ref values,
            } = progress
            && let Some(result) = self.compiled_call(function, values)
        {
            self.function_result = result.clone();
            machine.frames.pop();
            return self.finish_expression_progress(
                pending(machine),
                Ok(ExpressionProgress::Complete(result)),
            );
        }
        self.finish_expression_progress(pending(machine), Ok(progress))
    }

    fn can_start_save_game(&self) -> bool {
        if !self.system_phase.can_save() || self.save_game.is_some() {
            return false;
        }
        if self.shop_task.as_ref().is_some_and(|task| {
            matches!(
                task.stage,
                shop::ShopStage::WaitSystemAutoSave
                    | shop::ShopStage::AutoSaveSaveInfo
                    | shop::ShopStage::WaitAutoSaveSaveInfo
            )
        }) {
            return false;
        }
        !(self.train_control.skip_print
            && self.pending_begin.as_ref().is_some_and(|begin| {
                !matches!(
                    begin.phase,
                    brera_core::SystemPhase::First | brera_core::SystemPhase::TurnEnd
                )
            }))
    }

    #[inline(always)]
    fn advance_pending_work(&mut self) -> Option<VmEvent> {
        if self.default_title.is_some()
            && let Some(event) = self.advance_default_title()
        {
            return Some(self.flush_or(event));
        }
        if self.save_game.is_some()
            && let Some(event) = self.advance_save_game()
        {
            return Some(self.flush_or(event));
        }
        if self.shop_task.is_some()
            && let Some(event) = self.advance_shop()
        {
            return Some(self.flush_or(event));
        }
        if self.ablup_task.is_some()
            && let Some(event) = self.advance_ablup()
        {
            return Some(self.flush_or(event));
        }
        if self.train_task.is_some()
            && let Some(event) = self.advance_train()
        {
            return Some(self.flush_or(event));
        }
        let pending_span = self.pending_expression_span();
        self.resume_pending_expression().map(|event| {
            let event = self.guard_expression_event(event, pending_span);
            self.flush_or(event)
        })
    }

    pub(super) fn run_until(&mut self, budget: u32, return_depth: Option<usize>) -> VmEvent {
        if self.startup_output_pending {
            self.startup_output_pending = false;
            let projected = self.output.projected_line_count(self.line_count);
            self.line_count = projected.saturating_sub(self.startup_report_line_count);
            self.startup_report_line_count = 0;
            return VmEvent::OutputBatch {
                ops: self.output.take(),
            };
        }
        self.startup_phase = false;
        if let Some(event) = self.pending_event.take() {
            if matches!(event, VmEvent::Fault { .. }) {
                self.halted = true;
            }
            return event;
        }
        if self.halted {
            return VmEvent::Halt {
                result: self.result,
            };
        }
        if let Some(wait) = self.input.waiting() {
            return wait.event();
        }
        if let Some(wait) = &self.host_wait {
            return wait.event();
        }
        if !self.frame_initializer_pending()
            && let Some(event) = self.advance_pending_work()
        {
            return event;
        }
        let program = Arc::clone(&self.program);
        let mut remaining = budget.max(1);
        'run: while remaining > 0 {
            #[cfg(target_arch = "wasm32")]
            {
                self.jit.fuel = 0;
            }
            let initializing = self.frame_initializer_pending();
            if let Some(event) = self.advance_pending_work() {
                return event;
            }
            if initializing {
                remaining -= 1;
                continue;
            }
            #[cfg(target_arch = "wasm32")]
            if self.jit.sites.probe.is_some()
                && self
                    .jit
                    .sites
                    .reached(self.pc, self.call_stack.len(), remaining)
            {
                self.jit.retired += 1;
            }
            let instruction = loop {
                let instruction_pc = self.pc;
                let Some(instruction) = program.code.get(instruction_pc as usize) else {
                    if let Some(function) = self.current_function {
                        let (name, span) = self.program.function(function).map_or_else(
                            || ("<invalid>".to_owned(), Span::default()),
                            |function| (function.name.clone(), function.span),
                        );
                        return self.flush_or(self.fault(
                            "E_PC_RANGE",
                            &format!("function {name} ran past bytecode at pc {}", self.pc),
                            span,
                        ));
                    }
                    self.halted = true;
                    return self.flush_or(VmEvent::Halt {
                        result: self.result,
                    });
                };
                if let Some(builtin) = self
                    .instruction_builtins
                    .get(instruction_pc as usize)
                    .copied()
                    .flatten()
                {
                    self.record_builtin(u32::from(builtin.get() - 1));
                }
                if let Instruction::TrackBuiltin { builtin, .. } = instruction {
                    self.pc += 1;
                    self.record_builtin(*builtin);
                    continue;
                }
                if let Some(event) = self.debug_pause_before(instruction_pc, instruction.span()) {
                    return self.flush_or(event);
                }
                if matches!(instruction, Instruction::Set(_)) {
                    self.mark_for_header(instruction_pc);
                }
                self.pc += 1;
                let instruction_span = instruction.span();
                remaining -= 1;
                if (self.skip_display || self.train_control.skip_print)
                    && self.no_skip_depth == 0
                    && is_skippable_instruction(instruction)
                {
                    continue 'run;
                }
                if let Instruction::Add(value) = instruction
                    && let [ExprOp::Load(step)] = value.value.as_slice()
                    && self.for_step_uninitialized(*step)
                    && let Some(Instruction::Jump { target, .. }) =
                        program.code.get(self.pc as usize)
                    && let Some(Instruction::JumpIfLoopEnd(test)) =
                        program.code.get(*target as usize)
                    && test.step.variable == *step
                {
                    self.pc = test.target;
                    continue 'run;
                }
                if matches!(instruction, Instruction::JumpIfLoopEnd(_))
                    && let Some(plan) = self.metadata.row_transfers.get(&instruction_pc).copied()
                    && self.run_row_transfer(&plan, instruction_pc, &mut remaining)
                {
                    continue 'run;
                }
                #[cfg(target_arch = "wasm32")]
                if self.jit.enabled
                    && self.run_jit_region(instruction, instruction_pc, &mut remaining)
                {
                    continue 'run;
                }
                if let Some(result) = self.execute_fast_instruction(instruction) {
                    if let Err(event) = result {
                        let event = self.guard_expression_event(event, instruction_span);
                        return self.flush_or(event);
                    }
                    continue 'run;
                }
                let data_event = match instruction {
                    Instruction::PrintData(value) => Some(self.execute_print_data_borrowed(value)),
                    Instruction::StringData(value) => {
                        Some(self.execute_string_data_borrowed(value))
                    }
                    _ => None,
                };
                if let Some(result) = data_event {
                    let event = match result {
                        Ok(event) => event,
                        Err(event) => return self.flush_or(event),
                    };
                    if let Some(event) = event {
                        let event = self.guard_expression_event(event, instruction_span);
                        return self.flush_or(event);
                    }
                    if self.output.len() >= 256 {
                        return self.flush_or(VmEvent::Yield);
                    }
                    continue 'run;
                }
                break instruction.clone();
            };
            let instruction_span = instruction.span();
            #[cfg(target_arch = "wasm32")]
            {
                self.jit.fuel = remaining;
            }
            let event = match instruction {
                Instruction::TrackBuiltin { .. } => unreachable!(),
                Instruction::Print {
                    value,
                    plain,
                    newline,
                    column,
                    kana,
                    default_color,
                    span,
                    ..
                } => self.start_print_expression(
                    value,
                    PrintOptions {
                        plain,
                        newline,
                        column,
                        kana,
                        default_color,
                    },
                    span,
                ),
                Instruction::DebugPrint {
                    value,
                    newline,
                    span,
                } => self.start_debug_print_expression(value, newline, span),
                Instruction::DebugClear { .. } => {
                    self.output.push(OutputOp::DebugClear);
                    None
                }
                Instruction::PrintValues {
                    values,
                    newline,
                    kana,
                    default_color,
                    span,
                } => self.start_values_expression(
                    values,
                    ExpressionContinuation::Print {
                        newline,
                        kana,
                        default_color,
                    },
                    span,
                ),
                Instruction::PrintSingle {
                    values,
                    kana,
                    default_color,
                    span,
                    ..
                } => self.start_values_expression(
                    values,
                    ExpressionContinuation::PrintSingle {
                        kana,
                        default_color,
                    },
                    span,
                ),
                Instruction::PrintData(_) | Instruction::StringData(_) => unreachable!(),
                Instruction::PrintButton(value) => {
                    let brera_core::PrintButtonInstruction {
                        label,
                        value,
                        column,
                        span,
                    } = *value;
                    self.start_values_expression(
                        vec![label, value],
                        ExpressionContinuation::PrintButton { column },
                        span,
                    )
                }
                Instruction::HtmlPrint(value) => {
                    let brera_core::HtmlPrintInstruction {
                        value,
                        to_buffer,
                        span,
                    } = *value;
                    let has_to_buffer = to_buffer.is_some();
                    self.start_values_expression(
                        std::iter::once(value).chain(to_buffer).collect(),
                        ExpressionContinuation::HtmlPrint {
                            to_buffer: has_to_buffer,
                        },
                        span,
                    )
                }
                Instruction::HtmlPrintIsland { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::HtmlPrintIsland,
                    span,
                ),
                Instruction::HtmlPrintIslandClear { .. } => {
                    self.output.push(OutputOp::HtmlIslandClear);
                    None
                }
                Instruction::PrintImage(value) => {
                    let brera_core::PrintImageInstruction {
                        values,
                        pixels,
                        span,
                    } = *value;
                    self.start_values_expression(
                        values,
                        ExpressionContinuation::PrintImage { pixels },
                        span,
                    )
                }
                Instruction::PrintShape { kind, values, span } => {
                    let (values, pixels): (Vec<_>, Vec<_>) = values
                        .into_iter()
                        .map(|value| (value.value, value.pixels))
                        .unzip();
                    self.start_values_expression(
                        values,
                        ExpressionContinuation::PrintShape { kind, pixels },
                        span,
                    )
                }
                Instruction::PrintStatus {
                    kind,
                    character,
                    span,
                } => {
                    if let Some(character) = character {
                        self.start_values_expression(
                            vec![*character],
                            ExpressionContinuation::PrintStatus { kind },
                            span,
                        )
                    } else {
                        self.finish_status_print(kind, None, span).err()
                    }
                }
                Instruction::BreakButton { .. } => {
                    self.output.clear_button_generation();
                    self.output.push(OutputOp::BreakButton);
                    None
                }
                Instruction::ReuseLine { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::ReuseLine,
                    span,
                ),
                Instruction::SetFont { value, span } => {
                    if let Some(value) = value {
                        self.start_values_expression(
                            vec![*value],
                            ExpressionContinuation::SetFont,
                            span,
                        )
                    } else {
                        self.font_name
                            .clone_from(&self.program.project_config.font_name);
                        self.font_explicit = false;
                        self.output.push(OutputOp::Font { name: None });
                        None
                    }
                }
                Instruction::Alignment { value, .. } => {
                    self.alignment.clone_from(&value);
                    self.output.push(OutputOp::Alignment { value });
                    None
                }
                Instruction::FontStyle { value, add, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::FontStyle { add },
                    span,
                ),
                Instruction::ForceKana { mode, span } => self.start_values_expression(
                    vec![mode],
                    ExpressionContinuation::ForceKana,
                    span,
                ),
                Instruction::Set(value) => {
                    if let [ExprOp::Function(call)] = value.value.as_slice() {
                        self.borrowed_call(call, value.span, |machine| PendingExpression::Set {
                            machine,
                            target: value.target.clone(),
                            span: value.span,
                        })
                    } else if value.target.indices.is_empty()
                        && self
                            .program
                            .variable_layouts
                            .get(value.target.variable as usize)
                            .is_some_and(|layout| {
                                !layout.character && !layout.reference && !layout.forbidden
                            })
                        && let Some(result) = self.eval_simple_expression(&value.value, value.span)
                    {
                        result
                            .and_then(|result| {
                                let variable = self
                                    .resolve_reference_checked(value.target.variable, value.span)?;
                                self.set_checked_resolved(variable, Vec::new(), result, value.span)
                            })
                            .err()
                    } else {
                        let brera_core::SetInstruction {
                            target,
                            value,
                            span,
                        } = std::sync::Arc::unwrap_or_clone(value);
                        self.start_set_expression(value, target, span)
                    }
                }
                Instruction::SetInternal {
                    variable,
                    value,
                    span,
                } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::SetInternal { variable },
                    span,
                ),
                Instruction::SelectDispatch(_) => unreachable!(),
                Instruction::ValidateCase { .. } => None,
                Instruction::SetMany(value) => {
                    let brera_core::SetManyInstruction {
                        target,
                        values,
                        span,
                    } = *value;
                    self.start_values_expression(
                        values,
                        ExpressionContinuation::SetManyValues { target },
                        span,
                    )
                }
                Instruction::DataTableColumnOptions(value) => {
                    let brera_core::DataTableColumnOptionsInstruction {
                        table,
                        column,
                        defaults,
                        span,
                    } = *value;
                    let mut values = vec![table, column];
                    values.extend(defaults);
                    self.start_values_expression(
                        values,
                        ExpressionContinuation::DataTableColumnOptions,
                        span,
                    )
                }
                Instruction::Add(value) => {
                    let brera_core::AddInstruction {
                        target,
                        value,
                        span,
                    } = *value;
                    self.start_add_expression(value, target, span)
                }
                Instruction::Update(value) => {
                    if value.target.indices.is_empty()
                        && self
                            .program
                            .variable_layouts
                            .get(value.target.variable as usize)
                            .is_some_and(|layout| {
                                !layout.character && !layout.reference && !layout.forbidden
                            })
                        && let Some(result) = self.eval_simple_expression(&value.value, value.span)
                    {
                        result
                            .and_then(|right| {
                                let variable = self
                                    .resolve_reference_checked(value.target.variable, value.span)?;
                                let left = self.get_resolved(variable, &[]).clone();
                                let result =
                                    self.binary(value.operation, left, right, value.span)?;
                                self.set_checked_resolved(variable, Vec::new(), result, value.span)
                            })
                            .err()
                    } else if matches!(value.operation, BinaryOp::Div | BinaryOp::Rem) {
                        let brera_core::UpdateInstruction {
                            target,
                            value,
                            operation,
                            span,
                        } = *value;
                        self.start_values_expression(
                            vec![value],
                            ExpressionContinuation::UpdateRhsFirst {
                                variable: target.variable,
                                target: target.indices,
                                operation,
                            },
                            span,
                        )
                    } else {
                        let brera_core::UpdateInstruction {
                            target,
                            value,
                            operation,
                            span,
                        } = *value;
                        self.start_values_expression(
                            target.indices.clone(),
                            ExpressionContinuation::UpdateTargetFirst {
                                variable: target.variable,
                                target: target.indices,
                                value,
                                operation,
                            },
                            span,
                        )
                    }
                }
                Instruction::Times(value) => {
                    let brera_core::TimesInstruction {
                        target,
                        numerator,
                        denominator,
                        static_factor,
                        span,
                    } = *value;
                    self.start_values_expression(
                        target.indices.clone(),
                        ExpressionContinuation::TimesTarget {
                            variable: target.variable,
                            target: target.indices,
                            numerator,
                            denominator,
                            static_factor,
                        },
                        span,
                    )
                }
                Instruction::VarSet(value) => {
                    let brera_core::VarSetInstruction {
                        target,
                        value,
                        start,
                        end,
                        span,
                    } = *value;
                    self.start_values_expression(
                        target.indices,
                        ExpressionContinuation::VarSetTarget {
                            variable: target.variable,
                            value,
                            start,
                            end,
                        },
                        span,
                    )
                }
                Instruction::CharacterVarSet(value) => {
                    let brera_core::CharacterVarSetInstruction {
                        variable,
                        index,
                        value,
                        start,
                        end,
                        span,
                    } = *value;
                    self.start_character_varset(variable, index, value, start, end, span)
                }
                Instruction::VariableSize { variable, span } => {
                    self.write_variable_size(variable, span).err()
                }
                Instruction::SaveData(value) => {
                    let brera_core::SaveDataInstruction {
                        slot,
                        description,
                        span,
                    } = *value;
                    self.start_values_expression(
                        vec![slot],
                        ExpressionContinuation::SaveDataSlot { description },
                        span,
                    )
                }
                Instruction::DeleteData { slot, span } => self.start_values_expression(
                    vec![slot],
                    ExpressionContinuation::DeleteData,
                    span,
                ),
                Instruction::DeclareDynamic {
                    variable,
                    value,
                    span,
                } => {
                    self.invalidate_array_find_cache(variable);
                    self.capture_dynamic_declaration_scope(variable);
                    let layout = self.program.variable_layouts[variable as usize].clone();
                    if let Some(values) = self.data.dense_variables[variable as usize].as_mut() {
                        values.fill(default_value(&layout));
                        self.clear_dense_dirty(variable);
                    } else {
                        self.clear_array_storage(variable, &layout, None);
                    }
                    match value {
                        Some(value) => self.start_values_expression(
                            vec![*value],
                            ExpressionContinuation::DeclareDynamic { variable },
                            span,
                        ),
                        None => None,
                    }
                }
                Instruction::InitializeLocal {
                    variable,
                    values,
                    span,
                } => self.start_values_expression(
                    values,
                    ExpressionContinuation::InitializeLocal { variable },
                    span,
                ),
                Instruction::LoadData { slot, span } => {
                    self.start_values_expression(vec![slot], ExpressionContinuation::LoadData, span)
                }
                Instruction::LoadGlobal { span } => {
                    match self.suspend_host_with(
                        HostRequest::ReadGlobalData {
                            path: self.save_file_path("global.sav"),
                        },
                        HostContinuation::LoadGlobal,
                        span,
                    ) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    }
                }
                Instruction::SaveGlobal { span } => {
                    let document = match self.global_document() {
                        Ok(document) => document,
                        Err(error) => {
                            return self.flush_or(VmEvent::Fault {
                                fault: self.runtime_fault("E_SAVE_DATA", &error.to_string(), span),
                            });
                        }
                    };
                    match self.suspend_host_with(
                        HostRequest::WriteDataFile {
                            path: self.save_file_path("global.sav"),
                            file_type: 1,
                            document: std::sync::Arc::new(document),
                            binary: self.program.project_config.system_save_in_binary,
                            compressed: self.binary_save_compressed(),
                            utf8: self.text_save_uses_utf8(),
                        },
                        HostContinuation::SaveGlobal,
                        span,
                    ) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    }
                }
                Instruction::GetTime { span } => {
                    match self.suspend_host_with(
                        HostRequest::Clock,
                        HostContinuation::GetTime,
                        span,
                    ) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    }
                }
                Instruction::LoadChara { name, span } => self.start_values_expression(
                    vec![name],
                    ExpressionContinuation::LoadChara,
                    span,
                ),
                Instruction::SaveChara(value) => {
                    let brera_core::SaveCharaInstruction {
                        name,
                        description,
                        characters,
                        span,
                    } = *value;
                    let expressions = std::iter::once(name)
                        .chain(std::iter::once(description))
                        .chain(characters)
                        .collect::<Vec<_>>();
                    self.start_values_expression(
                        vec![expressions[0].clone()],
                        ExpressionContinuation::SaveCharaStage {
                            expressions,
                            next: 1,
                            values: Vec::new(),
                            character_count: None,
                            seen: Default::default(),
                        },
                        span,
                    )
                }
                Instruction::BindReference {
                    target,
                    source,
                    span,
                } => self.start_bind_reference(target, *source, span),
                Instruction::StringLength {
                    value,
                    unicode,
                    span,
                } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::StringLength { unicode },
                    span,
                ),
                Instruction::EncodeUnicode { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::EncodeUnicode,
                    span,
                ),
                Instruction::Randomize { seed, span } => self.start_values_expression(
                    vec![seed],
                    ExpressionContinuation::Randomize,
                    span,
                ),
                Instruction::DumpRandom { target, span } => {
                    self.dump_random_state(target, span).err()
                }
                Instruction::InitRandom { target, span } => {
                    self.init_random_state(target, span).err()
                }
                Instruction::BitUpdate(value) => {
                    let brera_core::BitUpdateInstruction {
                        target,
                        bits,
                        operation,
                        span,
                    } = *value;
                    if let Some(bit) = bits.first().cloned() {
                        self.start_values_expression(
                            vec![bit],
                            ExpressionContinuation::BitUpdateExpression {
                                variable: target.variable,
                                target: target.indices,
                                bits,
                                next: 1,
                                operation,
                            },
                            span,
                        )
                    } else {
                        None
                    }
                }
                Instruction::Split(value) => {
                    let brera_core::SplitInstruction {
                        value,
                        separator,
                        target,
                        count,
                        span,
                    } = *value;
                    let count_index_count = count.indices.len();
                    self.start_values_expression(
                        std::iter::once(value)
                            .chain(std::iter::once(separator))
                            .chain(count.indices)
                            .collect(),
                        ExpressionContinuation::Split {
                            target: target.variable,
                            count: count.variable,
                            count_index_count,
                        },
                        span,
                    )
                }
                Instruction::HtmlTagSplit(value) => {
                    let brera_core::HtmlTagSplitInstruction {
                        value,
                        output,
                        count,
                        span,
                    } = *value;
                    let count_index_count = count.indices.len();
                    self.start_values_expression(
                        std::iter::once(value).chain(count.indices).collect(),
                        ExpressionContinuation::HtmlTagSplit {
                            output,
                            count: count.variable,
                            count_index_count,
                        },
                        span,
                    )
                }
                Instruction::Swap(value) => {
                    let brera_core::SwapInstruction { left, right, span } = *value;
                    let left = match self.capture_target(left, span) {
                        Ok(target) => target,
                        Err(event) => return self.flush_or(event),
                    };
                    self.start_values_expression(
                        left.indices,
                        ExpressionContinuation::SwapLeft {
                            left_variable: left.variable,
                            right,
                        },
                        span,
                    )
                }
                Instruction::ArrayCopy(value) => {
                    let brera_core::ArrayCopyInstruction {
                        source,
                        destination,
                        span,
                    } = *value;
                    self.start_values_expression(
                        vec![source, destination],
                        ExpressionContinuation::ArrayCopy,
                        span,
                    )
                }
                Instruction::ArrayRemove(value) => {
                    let brera_core::ArrayRemoveInstruction {
                        target,
                        start,
                        count,
                        span,
                    } = *value;
                    let target = match self.capture_target(target, span) {
                        Ok(target) => target,
                        Err(event) => return self.flush_or(event),
                    };
                    let index_count = target.indices.len();
                    self.start_values_expression(
                        target.indices.into_iter().chain([start, count]).collect(),
                        ExpressionContinuation::ArrayRemove {
                            variable: target.variable,
                            index_count,
                        },
                        span,
                    )
                }
                Instruction::ArraySort(value) => {
                    let brera_core::ArraySortInstruction {
                        target,
                        descending,
                        start,
                        count,
                        span,
                    } = *value;
                    let target = match self.capture_target(target, span) {
                        Ok(target) => target,
                        Err(event) => return self.flush_or(event),
                    };
                    let index_count = target.indices.len();
                    let has_start = start.is_some();
                    self.start_values_expression(
                        target.indices.into_iter().chain(start).collect(),
                        ExpressionContinuation::ArraySortStart {
                            variable: target.variable,
                            index_count,
                            descending,
                            has_start,
                            count,
                        },
                        span,
                    )
                }
                Instruction::ArrayShift(value) => {
                    let brera_core::ArrayShiftInstruction {
                        target,
                        shift,
                        fill,
                        start,
                        count,
                        span,
                    } = *value;
                    let target = match self.capture_target(target, span) {
                        Ok(target) => target,
                        Err(event) => return self.flush_or(event),
                    };
                    self.start_values_expression(
                        target.indices,
                        ExpressionContinuation::ArrayShiftTarget {
                            variable: target.variable,
                            shift,
                            fill,
                            start,
                            count,
                        },
                        span,
                    )
                }
                Instruction::Jump { target, .. } => {
                    self.pc = target;
                    None
                }
                Instruction::DynamicGoto {
                    name,
                    optional,
                    missing_target,
                    span,
                } => self.start_values_expression(
                    vec![*name],
                    ExpressionContinuation::DynamicGoto {
                        optional,
                        missing_target,
                    },
                    span,
                ),
                Instruction::JumpIfFalse {
                    condition,
                    target,
                    span,
                } => self.start_jump_expression(condition, target, span),
                Instruction::JumpIfLoopEnd(value) => {
                    if value.variable.indices.is_empty()
                        && value.end.indices.is_empty()
                        && value.step.indices.is_empty()
                    {
                        let (variable, indices) =
                            match self.eval_target(&value.variable, value.span) {
                                Ok(target) => target,
                                Err(event) => return self.flush_or(event),
                            };
                        let (end, end_indices) = match self.eval_target(&value.end, value.span) {
                            Ok(target) => target,
                            Err(event) => return self.flush_or(event),
                        };
                        let (step, step_indices) = match self.eval_target(&value.step, value.span) {
                            Ok(target) => target,
                            Err(event) => return self.flush_or(event),
                        };
                        let current = self.get_resolved(variable, &indices).as_int();
                        let end = self.get_resolved(end, &end_indices).as_int();
                        let step = self.get_resolved(step, &step_indices).as_int();
                        self.jump_if_loop_end(current, end, step, value.target);
                        None
                    } else {
                        let step = match self.get_checked(value.step.variable, &[], value.span) {
                            Ok(step) => step.as_int(),
                            Err(event) => return self.flush_or(event),
                        };
                        if step == 0 {
                            self.pc = value.target;
                            continue;
                        }
                        let targets = vec![
                            value.variable.clone(),
                            value.end.clone(),
                            value.step.clone(),
                        ];
                        self.start_values_expression(
                            targets[0].indices.clone(),
                            ExpressionContinuation::LoopTest {
                                targets,
                                read: Vec::new(),
                                jump: value.target,
                            },
                            value.span,
                        )
                    }
                }
                Instruction::Call {
                    function,
                    arguments,
                    tail,
                    span,
                } => self.start_call(function, arguments, tail, span),
                Instruction::DynamicCall(value) => {
                    let brera_core::DynamicCallInstruction {
                        name,
                        arguments,
                        tail,
                        optional,
                        expression_only,
                        missing_target,
                        span,
                    } = *value;
                    self.start_values_expression(
                        vec![name],
                        ExpressionContinuation::DynamicCall {
                            arguments,
                            tail,
                            optional,
                            expression_only,
                            missing_target,
                        },
                        span,
                    )
                }
                Instruction::DefaultTitle { force, span } => {
                    let event = if !force && self.event_shop_callback_running() {
                        None
                    } else {
                        self.pending_begin = Some(PendingBegin {
                            function: None,
                            phase: SystemPhase::Title,
                            shop_auto_save: false,
                            span,
                        });
                        self.return_from_frame(0, return_depth, span)
                    };
                    self.reset_console_style();
                    event
                }
                Instruction::Begin {
                    function,
                    phase,
                    force,
                    span,
                } => {
                    let event = if !force && self.event_shop_callback_running() {
                        None
                    } else {
                        self.pending_begin = Some(PendingBegin {
                            function: Some(function),
                            phase,
                            shop_auto_save: phase == SystemPhase::Shop
                                && self.shop_begin_is_from_normal(),
                            span,
                        });
                        self.return_from_frame(0, return_depth, span)
                    };
                    self.reset_console_style();
                    event
                }
                Instruction::CallEvent { function, span } => {
                    let nested = self.call_stack.iter().any(|frame| frame.event_dispatch);
                    if nested {
                        return self.flush_or(self.fault(
                            "E_CALLEVENT_NESTED",
                            "CALLEVENT cannot run while another event group is active",
                            span,
                        ));
                    }
                    let Some(mut chain) = self
                        .program
                        .dispatch_chains
                        .get(function as usize)
                        .filter(|chain| !chain.is_empty())
                        .cloned()
                    else {
                        let Some(target) = self.program.function(function).cloned() else {
                            return self.flush_or(self.fault(
                                "E_CALLEVENT",
                                "invalid event handler id",
                                span,
                            ));
                        };
                        let name = if target.source_name.is_empty() {
                            &target.name
                        } else {
                            &target.source_name
                        };
                        if !target.callable && self.skipped_function(name) {
                            return self.flush_or(self.fault(
                                "E_CALL_SKIPPED",
                                &format!(
                                    "function {} was excluded after a compile error",
                                    target.name
                                ),
                                span,
                            ));
                        }
                        return self.flush_or(self.fault(
                            "E_CALLEVENT",
                            &format!("event handler {} has no dispatch chain", target.name),
                            span,
                        ));
                    };
                    let first = chain.remove(0);
                    let Some(target) = self.program.function(first).cloned() else {
                        return self.flush_or(self.fault(
                            "E_CALLEVENT",
                            "invalid event handler id",
                            span,
                        ));
                    };
                    if !target.callable {
                        return self.flush_or(self.fault(
                            "E_CALL_SKIPPED",
                            &format!(
                                "function {} was excluded after a compile error",
                                target.name
                            ),
                            span,
                        ));
                    }
                    let frame_state = match self.save_frame_state(self.current_function) {
                        Ok(frame_state) => frame_state,
                        Err(event) => return self.flush_or(event),
                    };
                    let temporary_state =
                        self.capture_reentered_temporaries(first, self.current_function, false);
                    if self.frame_has_suspending_initializer(first) {
                        let initialization = FrameInitializationCall::Dispatch {
                            function: first,
                            caller_function: self.current_function,
                            frame_state: frame_state.clone(),
                            temporary_state: temporary_state.clone(),
                            return_pc: self.pc,
                            event_dispatch: true,
                            event_single: target.event_single,
                            dispatch_remaining: chain.clone(),
                            dispatch_terminal: false,
                            expression_return_type: None,
                        };
                        match self.reset_frame_variables_for_call(first, initialization) {
                            Ok(Some(event)) => return self.flush_or(event),
                            Ok(None) => {}
                            Err(event) => {
                                self.restore_frame_state(frame_state);
                                self.restore_temporary_state(temporary_state);
                                return self.flush_or(event);
                            }
                        }
                    } else if let Err(event) = self.reset_frame_variables(Some(first)) {
                        self.restore_frame_state(frame_state);
                        self.restore_temporary_state(temporary_state);
                        return self.flush_or(event);
                    }
                    self.call_stack.push(CallFrame {
                        return_pc: self.pc,
                        function: self.current_function,
                        frame_state,
                        temporary_state,
                        tail_reference_sources: Vec::new(),
                        event_dispatch: true,
                        event_single: target.event_single,
                        dispatch_remaining: chain,
                        dispatch_terminal: false,
                        expression_return_type: None,
                    });
                    self.set_current_function(Some(first));
                    self.pc = target.entry;
                    None
                }
                Instruction::Return {
                    values,
                    function_value,
                    span,
                } => {
                    if let [code] = values.as_ref()
                        && let Some(result) = self.integer_return(code, span, function_value)
                    {
                        match result {
                            Ok(value) if function_value => {
                                self.function_result = Value::Int(value);
                                self.return_from_frame(self.result, return_depth, span)
                            }
                            Ok(value) => self.finish_return(
                                vec![Value::Int(value)],
                                false,
                                return_depth,
                                span,
                            ),
                            Err(event) => Some(event),
                        }
                    } else if function_value
                        && let [code] = values.as_ref()
                        && let Some(result) = self.simple_text_return(code, span)
                    {
                        match result {
                            Ok(value) => {
                                self.function_result = value;
                                self.return_from_frame(self.result, return_depth, span)
                            }
                            Err(event) => Some(event),
                        }
                    } else if let Some([ExprOp::Function(call)]) =
                        values.first().map(|code| code.as_slice())
                    {
                        self.borrowed_call(call, span, |machine| PendingExpression::Return {
                            machine,
                            expressions: values.clone(),
                            next: 1,
                            values: Vec::new(),
                            function_value,
                            return_depth,
                            span,
                        })
                    } else if let Some(first) = values.first().cloned() {
                        let machine = self.expression_machine(first, span, false);
                        self.continue_expression(PendingExpression::Return {
                            machine,
                            expressions: values,
                            next: 1,
                            values: Vec::new(),
                            function_value,
                            return_depth,
                            span,
                        })
                    } else {
                        self.finish_return(Vec::new(), function_value, return_depth, span)
                    }
                }
                Instruction::ReturnForm { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::ReturnForm { return_depth },
                    span,
                ),
                Instruction::Input {
                    string,
                    one,
                    buttons_only,
                    arguments,
                    span,
                } => {
                    if buttons_only && !self.output.line_is_empty() {
                        self.output.push(OutputOp::Newline);
                    }
                    self.start_values_expression(
                        arguments,
                        ExpressionContinuation::Input {
                            string,
                            one,
                            buttons_only,
                        },
                        span,
                    )
                }
                Instruction::InputAny { .. } => {
                    let wait = InputWait {
                        kind: InputKind::AnyValue,
                        one: false,
                        generation: 0,
                        input_site: None,
                        timeout_ms: None,
                        default_value: None,
                        display_time_remain: false,
                        timeout_message: None,
                        animation_interval_ms: None,
                        can_click: false,
                        accept_buttons: true,
                        accept_input: true,
                        stop_message_skip: false,
                        allowed_values: None,
                    };
                    Some(self.suspend_input(wait))
                }
                Instruction::TimedInput {
                    string,
                    one,
                    arguments,
                    span,
                } => self.start_values_expression(
                    arguments,
                    ExpressionContinuation::TimedInput { string, one },
                    span,
                ),
                Instruction::PrimitiveInput { timeout, span } => self.start_values_expression(
                    vec![timeout],
                    ExpressionContinuation::PrimitiveInput,
                    span,
                ),
                Instruction::Wait { any_key, force, .. } => {
                    if self.message_skip && !force {
                        None
                    } else {
                        self.message_skip = false;
                        self.clear_train_event_com_end_wait();
                        let mut wait = InputWait::plain(
                            if any_key {
                                InputKind::AnyKey
                            } else {
                                InputKind::EnterKey
                            },
                            true,
                        );
                        wait.stop_message_skip = force;
                        Some(self.suspend_input(wait))
                    }
                }
                Instruction::TimedWait(value) => {
                    let brera_core::TimedWaitInstruction {
                        timeout,
                        force,
                        span,
                    } = *value;
                    self.start_values_expression(
                        vec![timeout, force],
                        ExpressionContinuation::TimedWait,
                        span,
                    )
                }
                Instruction::ClearLine { lines, span } => self.start_values_expression(
                    vec![lines],
                    ExpressionContinuation::ClearLine,
                    span,
                ),
                Instruction::Redraw { mode, span } => {
                    self.start_values_expression(vec![mode], ExpressionContinuation::Redraw, span)
                }
                Instruction::SetColor {
                    components,
                    background,
                    span,
                } => self.start_values_expression(
                    components,
                    ExpressionContinuation::SetColor { background },
                    span,
                ),
                Instruction::SetNamedColor {
                    rgb, background, ..
                } => {
                    if background {
                        self.background_color = rgb;
                        self.output.push(OutputOp::SurfaceBackground { rgb });
                    } else {
                        self.foreground_color = rgb;
                        self.output.push(OutputOp::Color { rgb: Some(rgb) });
                    }
                    None
                }
                Instruction::ResetColor { background, .. } => {
                    if background {
                        self.background_color = self.program.project_config.background_color;
                        self.output.push(OutputOp::SurfaceBackground {
                            rgb: self.background_color,
                        });
                    } else {
                        self.foreground_color = self.program.project_config.foreground_color;
                        self.output.push(OutputOp::Color {
                            rgb: Some(self.foreground_color),
                        });
                    }
                    None
                }
                Instruction::ResetGlobal { .. } => self.reset_global_variables().err(),
                Instruction::ResetData { .. } => match self.reset_data_variables() {
                    Ok(()) => {
                        self.reset_console_style();
                        None
                    }
                    Err(event) => Some(event),
                },
                Instruction::ResetStain { character, span } => self.start_values_expression(
                    vec![character],
                    ExpressionContinuation::ResetStain,
                    span,
                ),
                Instruction::DrawLine {
                    value,
                    approximation,
                    span,
                } => {
                    if approximation {
                        self.record_approximation("DRAWLINE", "drawline-literal-argument", span);
                    }
                    match value {
                        Some(value) => self.start_values_expression(
                            vec![*value],
                            ExpressionContinuation::DrawLine,
                            span,
                        ),
                        None => {
                            self.output.push(self.rule_op());
                            None
                        }
                    }
                }
                Instruction::AddCharacters {
                    values,
                    default,
                    special,
                    span,
                } => {
                    if special && !self.program.project_config.sp_characters {
                        return self.flush_or(self.fault(
                            "E_SP_CHARACTER_DISABLED",
                            "SP character support is disabled",
                            span,
                        ));
                    }
                    if default {
                        let in_system_title = self
                            .current_function
                            .and_then(|function| self.program.function(function))
                            .is_some_and(|function| function.name == "SYSTEM_TITLE");
                        let parentless_debug =
                            self.program.debug_mode && self.call_stack.is_empty();
                        if !in_system_title && !parentless_debug {
                            return self.flush_or(self.fault(
                                "E_ADDDEFCHARA_CONTEXT",
                                "ADDDEFCHARA is only valid in SYSTEM_TITLE",
                                span,
                            ));
                        }
                        let mut values = vec![0];
                        let default = self
                            .variable_ids
                            .get("GAMEBASE_DEFAULTCHARA")
                            .map(|id| self.get(*id, &[]).as_int())
                            .unwrap_or(-1);
                        if default > 0 {
                            values.push(default);
                        }
                        if let Err(event) = self.ensure_character_capacity(values.len(), span) {
                            return self.flush_or(event);
                        }
                        for csv_no in values {
                            if let Err(event) = self.add_character_from_csv_no(csv_no, span) {
                                return self.flush_or(event);
                            }
                        }
                        None
                    } else if let Some(first) = values.first().cloned() {
                        self.start_values_expression(
                            vec![first],
                            ExpressionContinuation::AddCharacters {
                                expressions: values,
                                next: 1,
                                special,
                            },
                            span,
                        )
                    } else {
                        None
                    }
                }
                Instruction::CharacterOperation {
                    operation,
                    values,
                    span,
                } => {
                    if operation == CharacterOperation::AddCopy {
                        let Some(first) = values.first().cloned() else {
                            continue;
                        };
                        self.start_values_expression(
                            vec![first],
                            ExpressionContinuation::AddCopyCharacters {
                                expressions: values,
                                next: 1,
                            },
                            span,
                        )
                    } else {
                        self.start_values_expression(
                            values,
                            ExpressionContinuation::CharacterOperation { operation },
                            span,
                        )
                    }
                }
                Instruction::PickupCharacters(value) => {
                    let brera_core::PickupCharactersInstruction {
                        values,
                        allow_negative,
                        span,
                    } = *value;
                    let Some(first) = values.first().cloned() else {
                        self.pickup_characters(&[]);
                        continue;
                    };
                    self.start_values_expression(
                        vec![first],
                        ExpressionContinuation::PickupCharacters {
                            expressions: values,
                            allow_negative,
                            next: 1,
                            slots: Vec::new(),
                            initial_count: self.data.character_count,
                        },
                        span,
                    )
                }
                Instruction::SortCharacters {
                    key,
                    descending,
                    span,
                } => self.start_values_expression(
                    key.indices,
                    ExpressionContinuation::SortCharacters {
                        variable: key.variable,
                        descending,
                    },
                    span,
                ),
                Instruction::ParameterUpdate { character, span } => {
                    if let Some(character) = character {
                        self.start_values_expression(
                            vec![*character],
                            ExpressionContinuation::ParameterUpdate,
                            span,
                        )
                    } else {
                        let target = self
                            .resolve_variable("TARGET")
                            .map(|target| self.get(target, &[]).as_int())
                            .unwrap_or(0);
                        self.update_parameters(target, false, span).err()
                    }
                }
                Instruction::Throw { value, span } => {
                    self.start_values_expression(vec![value], ExpressionContinuation::Throw, span)
                }
                Instruction::Assert { condition, span } => self.start_values_expression(
                    vec![condition],
                    ExpressionContinuation::Assert,
                    span,
                ),
                Instruction::Restart { span } => {
                    let Some(function) = self
                        .current_function
                        .and_then(|id| self.program.function(id))
                        .cloned()
                    else {
                        return self.flush_or(self.fault(
                            "E_RESTART",
                            "RESTART was used outside a function",
                            span,
                        ));
                    };
                    self.pc = function.entry;
                    None
                }
                Instruction::Quit {
                    restart,
                    confirm,
                    span,
                } => {
                    self.halted = true;
                    let builtin = match (restart, confirm) {
                        (false, true) => "QUIT",
                        (true, true) => "QUIT_AND_RESTART",
                        (false, false) => "FORCE_QUIT",
                        (true, false) => "FORCE_QUIT_AND_RESTART",
                    };
                    self.record_approximation(builtin, "host-managed-quit-lifecycle", span);
                    Some(VmEvent::Quit { restart, confirm })
                }
                Instruction::SkipDisplay { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::SkipDisplay,
                    span,
                ),
                Instruction::MessageSkip { value, span } => self.start_values_expression(
                    vec![value],
                    ExpressionContinuation::MessageSkip,
                    span,
                ),
                Instruction::NoSkip { enter, span } => {
                    if enter {
                        self.no_skip_depth = self.no_skip_depth.saturating_add(1);
                        None
                    } else if self.no_skip_depth == 0 {
                        Some(self.fault("E_ENDNOSKIP", "ENDNOSKIP has no matching NOSKIP", span))
                    } else {
                        self.no_skip_depth -= 1;
                        None
                    }
                }
                Instruction::Await { timeout, span } => self.start_values_expression(
                    timeout.into_iter().map(|value| *value).collect(),
                    ExpressionContinuation::Await,
                    span,
                ),
                Instruction::UpdateCheck { span } => {
                    if self.program.project_config.forbid_update_check {
                        self.store_host_result(4, String::new());
                        None
                    } else {
                        let request = HostRequest::UpdateCheck {
                            url: self.string_variable("GAMEBASE_URL"),
                            version: self.string_variable("GAMEBASE_VERSIONNAME"),
                        };
                        match self.suspend_host_with(request, HostContinuation::UpdateCheck, span) {
                            Ok(event) => Some(event),
                            Err(fault) => Some(VmEvent::Fault { fault }),
                        }
                    }
                }
                Instruction::SaveGame { save, span } => {
                    if !self.can_start_save_game() {
                        Some(self.fault(
                            "E_SAVEGAME_PHASE",
                            "SAVEGAME/LOADGAME is only available in a save-capable system phase",
                            span,
                        ))
                    } else if self.expression_call_active() {
                        Some(self.fault(
                            "E_EXPR_SUSPEND",
                            "expression functions cannot wait for input",
                            span,
                        ))
                    } else {
                        self.save_game = Some(SaveGameTask {
                            save,
                            slots: Vec::new(),
                            next_slot: 0,
                            page: 0,
                            selected: None,
                            stage: SaveGameStage::ReadSlots,
                            caller_depth: self.call_stack.len(),
                            opening: false,
                            span,
                        });
                        self.advance_save_game()
                    }
                }
                Instruction::CallTrain { count, span } => self.start_values_expression(
                    vec![count],
                    ExpressionContinuation::CallTrain,
                    span,
                ),
                Instruction::StopCallTrain { span } => {
                    if !self.train_control.active {
                        None
                    } else {
                        self.train_control = TrainControl::default();
                        self.function_ids
                            .get("CALLTRAINEND")
                            .copied()
                            .and_then(|function| {
                                self.start_call(function, std::sync::Arc::from([]), false, span)
                            })
                    }
                }
                Instruction::DoTrain { command, span } => self.start_values_expression(
                    vec![command],
                    ExpressionContinuation::DoTrain,
                    span,
                ),
                Instruction::Audio(value) => {
                    let brera_core::AudioInstruction {
                        command,
                        path,
                        value,
                        span,
                    } = *value;
                    let has_path = path.is_some();
                    let has_value = value.is_some();
                    self.start_values_expression(
                        path.into_iter().chain(value).collect(),
                        ExpressionContinuation::Audio {
                            command,
                            has_path,
                            has_value,
                        },
                        span,
                    )
                }
                Instruction::TextBox { command, span } => {
                    match self.suspend_host_with(
                        HostRequest::TextBox {
                            command,
                            text: None,
                        },
                        HostContinuation::TextBox,
                        span,
                    ) {
                        Ok(event) => Some(event),
                        Err(fault) => Some(VmEvent::Fault { fault }),
                    }
                }
                Instruction::Tooltip {
                    command,
                    arguments,
                    span,
                } => self.start_values_expression(
                    arguments,
                    ExpressionContinuation::Tooltip { command },
                    span,
                ),
                Instruction::BackgroundImage {
                    command,
                    arguments,
                    span,
                } => self.start_values_expression(
                    arguments,
                    ExpressionContinuation::BackgroundImage { command },
                    span,
                ),
                Instruction::Graphics(value) => {
                    let brera_core::GraphicsInstruction {
                        command,
                        mut arguments,
                        matrix,
                        span,
                    } = *value;
                    let matrix = matrix.map(|matrix| {
                        let index_count = matrix.indices.len();
                        arguments.extend(matrix.indices);
                        (matrix.variable, index_count)
                    });
                    let argument_count =
                        arguments.len() - matrix.as_ref().map_or(0, |(_, count)| *count);
                    if let Some(first) = arguments.first().cloned() {
                        let mut machine = self.expression_machine(Vec::new().into(), span, false);
                        machine.push(
                            first,
                            ExpressionSink::StatementGraphicsArgument {
                                state: GraphicsStatementState {
                                    command,
                                    argument_count,
                                    arguments,
                                    matrix,
                                    next: 1,
                                    values: Vec::new(),
                                    guarded: false,
                                    sprite_identity: None,
                                    selected_sprite_identity: None,
                                },
                            },
                        );
                        self.continue_expression(PendingExpression::Values {
                            machine,
                            expressions: Vec::new(),
                            next: 0,
                            values: Vec::new(),
                            continuation: Box::new(ExpressionContinuation::GraphicsStatementDone),
                            span,
                        })
                    } else {
                        self.start_values_expression(
                            arguments,
                            ExpressionContinuation::Graphics { command, matrix },
                            span,
                        )
                    }
                }
                Instruction::Fault(value) => {
                    Some(self.fault(&value.code, &value.message, value.span))
                }
                Instruction::Yield { .. } => Some(VmEvent::Yield),
                Instruction::Halt { .. } => {
                    self.halted = true;
                    Some(VmEvent::Halt {
                        result: self.result,
                    })
                }
            };
            #[cfg(target_arch = "wasm32")]
            {
                remaining = self.jit.fuel;
            }
            if let Some(event) = event {
                let event = self.guard_expression_event(event, instruction_span);
                return self.flush_or(event);
            }
            if self.output.len() >= 256 {
                return self.flush_or(VmEvent::Yield);
            }
        }
        self.flush_or(VmEvent::Yield)
    }

    fn execute_fast_instruction(
        &mut self,
        instruction: &Instruction,
    ) -> Option<Result<(), VmEvent>> {
        match instruction {
            Instruction::Jump { target, .. } => {
                self.pc = *target;
                Some(Ok(()))
            }
            Instruction::SelectDispatch(value) => {
                let target = match self.get(value.variable, &[]) {
                    Value::Int(selected) => value
                        .integers
                        .binary_search_by_key(selected, |case| case.value)
                        .ok()
                        .map(|index| value.integers[index].target),
                    Value::Text(selected) => {
                        selected.as_str().and_then(|s| self.string_case(value, s))
                    }
                    Value::Empty => None,
                };
                self.pc = target.unwrap_or(value.fallback);
                Some(Ok(()))
            }
            Instruction::SetInternal {
                variable,
                value,
                span,
            } => {
                let value = self.single_value(value)?;
                Some(self.set_checked(*variable, Vec::new(), value, *span))
            }
            Instruction::ValidateCase { .. } => Some(Ok(())),
            Instruction::Add(value)
                if value.target.indices.is_empty()
                    && self
                        .program
                        .variable_layouts
                        .get(value.target.variable as usize)
                        .is_some_and(|layout| {
                            !layout.character
                                && !layout.reference
                                && !layout.forbidden
                                && layout.value_type == ValueType::Integer
                        }) =>
            {
                self.eval_simple_integer_expression(&value.value, value.span)
                    .map(|result| {
                        result.and_then(|right| {
                            let variable =
                                self.resolve_reference_checked(value.target.variable, value.span)?;
                            let result = self
                                .get_resolved(variable, &[])
                                .as_int()
                                .wrapping_add(right);
                            self.set_checked_resolved(
                                variable,
                                Vec::new(),
                                Value::Int(result),
                                value.span,
                            )
                        })
                    })
            }
            Instruction::Add(value)
                if matches!(value.value.as_slice(), [ExprOp::Int(_)])
                    && self.simple_character_target_supported(&value.target) =>
            {
                self.execute_simple_character_add(&value.target, &value.value, value.span)
            }
            Instruction::Add(value)
                if self.simple_integer_target_supported(&value.target, &value.value) =>
            {
                self.execute_simple_integer_target(
                    &value.target,
                    &value.value,
                    true,
                    false,
                    value.span,
                )
            }
            Instruction::Set(value)
                if value.target.indices.is_empty()
                    && self
                        .program
                        .variable_layouts
                        .get(value.target.variable as usize)
                        .is_some_and(|layout| {
                            !layout.character && !layout.reference && !layout.forbidden
                        }) =>
            {
                if self.program.variable_layouts[value.target.variable as usize].value_type
                    == ValueType::Integer
                {
                    return self
                        .eval_simple_integer_expression(&value.value, value.span)
                        .map(|result| {
                            result.and_then(|result| {
                                let variable = self
                                    .resolve_reference_checked(value.target.variable, value.span)?;
                                self.set_checked_resolved(
                                    variable,
                                    Vec::new(),
                                    Value::Int(result),
                                    value.span,
                                )
                            })
                        });
                }
                self.eval_simple_expression(&value.value, value.span)
                    .map(|result| {
                        result.and_then(|result| {
                            let variable =
                                self.resolve_reference_checked(value.target.variable, value.span)?;
                            self.set_checked_resolved(variable, Vec::new(), result, value.span)
                        })
                    })
            }
            Instruction::Set(value) if self.simple_character_target_supported(&value.target) => {
                let right = match self.eval_simple_integer_expression(&value.value, value.span)? {
                    Ok(v) => v,
                    Err(event) => return Some(Err(event)),
                };
                let indices = self.simple_indices(&value.target.indices)?;
                Some(self.set_checked(
                    value.target.variable,
                    indices.into_vec(),
                    Value::Int(right),
                    value.span,
                ))
            }
            Instruction::Set(value)
                if self.simple_integer_target_supported(&value.target, &value.value) =>
            {
                self.execute_simple_integer_target(
                    &value.target,
                    &value.value,
                    false,
                    false,
                    value.span,
                )
            }
            Instruction::Update(value)
                if value.target.indices.is_empty()
                    && self
                        .program
                        .variable_layouts
                        .get(value.target.variable as usize)
                        .is_some_and(|layout| {
                            !layout.character && !layout.reference && !layout.forbidden
                        }) =>
            {
                if self.program.variable_layouts[value.target.variable as usize].value_type
                    == ValueType::Integer
                {
                    return self
                        .eval_simple_integer_expression(&value.value, value.span)
                        .map(|result| {
                            result.and_then(|right| {
                                let variable = self
                                    .resolve_reference_checked(value.target.variable, value.span)?;
                                let left = self.get_resolved(variable, &[]).as_int();
                                let result =
                                    self.binary_integer(value.operation, left, right, value.span)?;
                                self.set_checked_resolved(
                                    variable,
                                    Vec::new(),
                                    Value::Int(result),
                                    value.span,
                                )
                            })
                        });
                }
                self.eval_simple_expression(&value.value, value.span)
                    .map(|result| {
                        result.and_then(|right| {
                            let variable =
                                self.resolve_reference_checked(value.target.variable, value.span)?;
                            let left = self.get_resolved(variable, &[]).clone();
                            let result = self.binary(value.operation, left, right, value.span)?;
                            self.set_checked_resolved(variable, Vec::new(), result, value.span)
                        })
                    })
            }
            Instruction::Update(value)
                if value.operation == BinaryOp::Add
                    && self.simple_character_target_supported(&value.target) =>
            {
                self.execute_simple_character_add(&value.target, &value.value, value.span)
            }
            Instruction::Update(value)
                if value.operation == BinaryOp::Add
                    && self.simple_integer_target_supported(&value.target, &value.value) =>
            {
                self.execute_simple_integer_target(
                    &value.target,
                    &value.value,
                    true,
                    true,
                    value.span,
                )
            }
            Instruction::JumpIfFalse {
                condition,
                target,
                span,
            } => self
                .eval_simple_integer_expression(condition, *span)
                .map(|result| {
                    result.map(|value| {
                        if value == 0 {
                            self.pc = *target;
                        }
                    })
                }),
            Instruction::JumpIfLoopEnd(value)
                if value.end.indices.is_empty() && value.step.indices.is_empty() =>
            {
                let step = self.plain_integer_load(value.step.variable)?;
                if step == 0 && !value.variable.indices.is_empty() {
                    self.pc = value.target;
                    return Some(Ok(()));
                }
                let indices = self.simple_indices(&value.variable.indices)?;
                let current = self.plain_integer_at(value.variable.variable, &indices)?;
                let end = self.plain_integer_load(value.end.variable)?;
                self.jump_if_loop_end(current, end, step, value.target);
                Some(Ok(()))
            }
            _ => None,
        }
    }

    pub(super) fn jump_if_loop_end(&mut self, current: i64, end: i64, step: i64, target: u32) {
        if step == 0 || (step > 0 && current >= end) || (step < 0 && current <= end) {
            self.pc = target;
        }
    }

    fn execute_print_data_borrowed(
        &mut self,
        value: &brera_core::PrintDataInstruction,
    ) -> Result<Option<VmEvent>, VmEvent> {
        if value.choices.is_empty() {
            return Ok(None);
        }
        let selected = self
            .data
            .rng
            .next_int(value.choices.len() as i64)
            .unwrap_or_default() as usize;
        if let Some(target) = &value.target {
            return Ok(self.start_values_expression(
                target.indices.clone(),
                ExpressionContinuation::PrintDataTarget {
                    variable: target.variable,
                    selected: selected as i64,
                    expressions: value.choices[selected].clone(),
                    newline: value.newline,
                    wait: value.wait,
                    kana: value.kana,
                    default_color: value.default_color,
                },
                value.span,
            ));
        }
        Ok(self.start_print_data(
            value.choices[selected].clone(),
            value.newline,
            value.wait,
            value.kana,
            value.default_color,
            value.span,
        ))
    }

    fn execute_string_data_borrowed(
        &mut self,
        value: &brera_core::StringDataInstruction,
    ) -> Result<Option<VmEvent>, VmEvent> {
        if value.choices.is_empty() {
            return Ok(None);
        }
        let selected = self
            .data
            .rng
            .next_int(value.choices.len() as i64)
            .unwrap_or_default() as usize;
        Ok(self.start_values_expression(
            value.choices[selected].clone(),
            ExpressionContinuation::StringData {
                target: value.target.clone(),
            },
            value.span,
        ))
    }

    fn simple_character_target_supported(&self, target: &VariableTarget) -> bool {
        self.program
            .variable_layouts
            .get(target.variable as usize)
            .is_some_and(|layout| {
                layout.character
                    && !layout.reference
                    && !layout.forbidden
                    && !layout.constant
                    && layout.value_type == ValueType::Integer
                    && layout.computed == brera_core::ComputedVariable::None
                    && target.indices.len() == layout.dimensions.len() + 1
            })
    }

    fn execute_simple_character_add(
        &mut self,
        target: &VariableTarget,
        value: &ExprCode,
        span: Span,
    ) -> Option<Result<(), VmEvent>> {
        let operand = |code: &ExprCode| match code.as_slice() {
            [ExprOp::Int(value)] => Some(*value),
            [ExprOp::Load(variable)] => self.plain_integer_load(*variable),
            _ => None,
        };
        let rhs = operand(value)?;
        let indices = target
            .indices
            .iter()
            .map(operand)
            .collect::<Option<SmallVec<[i64; 4]>>>()?;
        Some(
            self.get_checked(target.variable, &indices, span)
                .and_then(|left| {
                    self.set_checked(
                        target.variable,
                        indices.into_vec(),
                        Value::Int(left.as_int().wrapping_add(rhs)),
                        span,
                    )
                }),
        )
    }

    fn simple_integer_target_supported(&self, target: &VariableTarget, value: &ExprCode) -> bool {
        if target.indices.is_empty() {
            return false;
        }
        let Some(layout) = self.program.variable_layouts.get(target.variable as usize) else {
            return false;
        };
        !layout.character
            && !layout.reference
            && !layout.forbidden
            && layout.value_type == ValueType::Integer
            && self.simple_integer_expression_supported(value)
            && target
                .indices
                .iter()
                .all(|index| self.simple_integer_expression_supported(index))
    }

    #[cfg(test)]
    pub(super) fn simple_integer_target_supported_for_tests(
        &self,
        target: &VariableTarget,
        value: &ExprCode,
    ) -> bool {
        self.simple_integer_target_supported(target, value)
    }

    fn simple_integer_expression_supported(&self, code: &ExprCode) -> bool {
        let mut depth = 0_usize;
        for op in code {
            match op {
                ExprOp::Int(_) => depth += 1,
                ExprOp::Load(variable) => {
                    if self
                        .program
                        .variable_layouts
                        .get(*variable as usize)
                        .is_none_or(|layout| layout.value_type != ValueType::Integer)
                    {
                        return false;
                    }
                    depth += 1;
                }
                ExprOp::Unary(_) => {
                    if depth == 0 {
                        return false;
                    }
                }
                ExprOp::Binary(_) => {
                    if depth < 2 {
                        return false;
                    }
                    depth -= 1;
                }
                ExprOp::BinaryRightFirst(expression) => {
                    if depth != 1
                        || !matches!(expression.operation, BinaryOp::Div | BinaryOp::Rem)
                        || !self.simple_integer_expression_supported(&expression.left)
                    {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        depth == 1
    }

    fn execute_simple_integer_target(
        &mut self,
        target: &VariableTarget,
        value: &ExprCode,
        add: bool,
        indices_first: bool,
        span: Span,
    ) -> Option<Result<(), VmEvent>> {
        if indices_first {
            let indices = match self.eval_simple_integer_indices(target, span) {
                Some(Ok(indices)) => indices,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            let variable = match self.resolve_reference_checked(target.variable, span) {
                Ok(variable) => variable,
                Err(event) => return Some(Err(event)),
            };
            let current = match self.get_checked(variable, &indices, span) {
                Ok(value) => value.as_int(),
                Err(event) => return Some(Err(event)),
            };
            let value = match self.eval_simple_integer_expression(value, span) {
                Some(Ok(value)) => value,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            let indices = match self.eval_simple_integer_indices(target, span) {
                Some(Ok(indices)) => indices,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            return Some(self.set_simple_integer_target(
                variable,
                &indices,
                current.wrapping_add(value),
                span,
            ));
        }
        let (value, indices) = {
            let value = match self.eval_simple_integer_expression(value, span) {
                Some(Ok(value)) => value,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            let indices = match self.eval_simple_integer_indices(target, span) {
                Some(Ok(indices)) => indices,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            (value, indices)
        };
        let variable = match self.resolve_reference_checked(target.variable, span) {
            Ok(variable) => variable,
            Err(event) => return Some(Err(event)),
        };
        let value = if add {
            self.get_resolved(variable, &indices)
                .as_int()
                .wrapping_add(value)
        } else {
            value
        };
        Some(self.set_simple_integer_target(variable, &indices, value, span))
    }

    fn eval_simple_integer_indices(
        &mut self,
        target: &VariableTarget,
        span: Span,
    ) -> Option<Result<SmallVec<[i64; 4]>, VmEvent>> {
        let mut indices = SmallVec::<[i64; 4]>::with_capacity(target.indices.len());
        for index in &target.indices {
            let index = match self.eval_simple_integer_expression(index, span) {
                Some(Ok(index)) => index,
                Some(Err(event)) => return Some(Err(event)),
                None => return None,
            };
            indices.push(index);
        }
        Some(Ok(indices))
    }

    fn set_simple_integer_target(
        &mut self,
        variable: VariableId,
        indices: &[i64],
        value: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.constant {
            return Err(self.fault("E_CONST_WRITE", "cannot assign to a CONST variable", span));
        }
        if indices.iter().any(|index| *index < 0) {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is negative",
                span,
                variable,
                indices,
            ));
        }
        let Some(flat) = flatten_index(&layout.dimensions, indices) else {
            return Err(self.indexed_fault(
                "E_INDEX_RANGE",
                "array index is out of range",
                span,
                variable,
                indices,
            ));
        };
        self.invalidate_array_find_cache(variable);
        if let Some(Some(values)) = self.data.dense_variables.get_mut(variable as usize) {
            let Some(slot) = values.get_mut(flat) else {
                return Err(self.indexed_fault(
                    "E_INDEX_RANGE",
                    "array index is out of range",
                    span,
                    variable,
                    indices,
                ));
            };
            *slot = Value::Int(value);
            if let Some(Some(dirty)) = self.data.dense_dirty.get_mut(variable as usize)
                && let Some(flag) = dirty.get_mut(flat)
                && !*flag
            {
                *flag = true;
                if let Some(indices) = self
                    .data
                    .dense_dirty_indices
                    .get_mut(variable as usize)
                    .and_then(Option::as_mut)
                {
                    indices.push(flat);
                }
            }
            Ok(())
        } else {
            self.set_checked_resolved(variable, indices.to_vec(), Value::Int(value), span)
        }
    }
}
