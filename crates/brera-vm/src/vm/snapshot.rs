use super::*;
use super::{ablup::AblupStage, shop::ShopStage, train::TrainStage};

#[path = "snapshot_view.rs"]
mod view;

struct SnapshotWaits {
    waiting: Option<InputWait>,
    input_generation: u64,
    host_wait: Option<HostWait>,
    host_generation: u64,
    pending_event: Option<VmEvent>,
}

impl Vm {
    pub fn restore(
        program: impl Into<Arc<Program>>,
        snapshot: VmSnapshot,
    ) -> Result<Self, SnapshotError> {
        let program = program.into();
        Self::restore_with_metadata(program, snapshot, None)
    }

    pub(in crate::vm) fn restore_with_metadata(
        program: Arc<Program>,
        mut snapshot: VmSnapshot,
        metadata: Option<Arc<RuntimeMetadata>>,
    ) -> Result<Self, SnapshotError> {
        if snapshot.version != SNAPSHOT_VERSION {
            return Err(SnapshotError::Version(snapshot.version));
        }
        let metadata = metadata.unwrap_or_else(|| Arc::new(RuntimeMetadata::new(&program)));
        let compatibility = &snapshot.continuation_compatibility;
        let expected = metadata.compatibility(&program);
        if compatibility.version != expected.version {
            return Err(SnapshotError::ContinuationFormat(compatibility.version));
        }
        if compatibility.vm_abi != expected.vm_abi {
            return Err(SnapshotError::ContinuationAbi(compatibility.vm_abi));
        }
        if compatibility.digest != expected.digest {
            return Err(SnapshotError::Program);
        }
        if let Some(base) = &snapshot.runtime_string_base {
            if base.len as usize != program.strings.len() {
                return Err(SnapshotError::Malformed("runtime string table"));
            }
        } else if !snapshot.runtime_strings.starts_with(&program.strings) {
            return Err(SnapshotError::Malformed("runtime string table"));
        }
        if let Some(begin) = &snapshot.pending_begin {
            let target = match begin.phase {
                SystemPhase::Title => "SYSTEM_TITLE",
                SystemPhase::First => "EVENTFIRST",
                SystemPhase::Shop => "SHOW_SHOP",
                SystemPhase::Train => "SHOW_STATUS",
                SystemPhase::AfterTrain => "EVENTEND",
                SystemPhase::TurnEnd => "EVENTTURNEND",
                SystemPhase::Ablup => "SHOW_JUEL",
            };
            if (snapshot.current_function.is_none() && snapshot.shop_task.is_none())
                || match begin.function {
                    Some(function) => metadata.function_ids.get(target).copied() != Some(function),
                    None => begin.phase != SystemPhase::Title || program.entry.is_some(),
                }
            {
                return Err(SnapshotError::Malformed("pending BEGIN"));
            }
        }
        if snapshot
            .runtime_string_base
            .as_ref()
            .is_some_and(|base| base.digest != metadata.runtime_string_base.digest)
        {
            return Err(SnapshotError::Malformed("runtime string table"));
        }
        validate_runtime_strings(&snapshot, &program, &metadata)?;
        validate_snapshot_restore_integrity(&snapshot)?;
        validate_snapshot_budgets(&snapshot)?;
        validate_temporary_states(&snapshot, &program, &metadata.for_step_variables)?;
        validate_train_task(&snapshot, &program)?;
        if matches!(snapshot.pending_event, Some(VmEvent::Fault { .. })) {
            snapshot.halted = true;
        }
        validate_pending_expressions(&snapshot, &program, &metadata.for_step_variables)?;
        if snapshot.host_initial_values.len() > 1 {
            return Err(SnapshotError::Malformed("host initial value"));
        }
        let mut host_initial_values = HashMap::with_capacity(snapshot.host_initial_values.len());
        for initial in &snapshot.host_initial_values {
            if host_initial_values
                .insert(initial.variable, initial.value.clone())
                .is_some()
                || !matches!(initial.value, InitialValue::String(_))
                || program
                    .variables
                    .get(initial.variable as usize)
                    .is_none_or(|name| !name.eq_ignore_ascii_case("DRAWLINESTR"))
                || !program.initial_variables.iter().any(|candidate| {
                    candidate.variable == initial.variable && candidate.indices.is_empty()
                })
            {
                return Err(SnapshotError::Malformed("host initial value"));
            }
        }
        super::persistence::normalize_xml_identity_snapshot(&mut snapshot)?;
        if snapshot.executed_functions.len() != program.functions.len() {
            return Err(SnapshotError::Malformed("execution function state"));
        }
        if snapshot.executed_builtins.len() != BUILTINS.len() {
            return Err(SnapshotError::Malformed("execution builtin state"));
        }
        if snapshot.host_wait.as_ref().is_some_and(|wait| {
            matches!(
                &wait.continuation,
                HostContinuation::ExpressionDataTableRowAdd {
                    table,
                    generation,
                    ..
                } if !snapshot.data_tables.contains_key(table)
                    && !generation.is_some_and(|generation| {
                        snapshot.retired_data_tables.contains_key(&generation)
                    })
            )
        }) {
            return Err(SnapshotError::Malformed("data table host wait"));
        }
        if snapshot.pc as usize > program.code.len()
            || snapshot.variables.len() != program.variables.len()
            || snapshot.dense_variables.len() != program.variables.len()
            || snapshot.call_stack.iter().any(|frame| {
                frame.return_pc as usize > program.code.len()
                    || frame.function.is_some_and(|id| {
                        program
                            .function(id)
                            .is_none_or(|function| !function.callable)
                    })
            })
            || snapshot.current_function.is_some_and(|id| {
                program
                    .function(id)
                    .is_none_or(|function| !function.callable)
            })
            || snapshot
                .indexed_variables
                .iter()
                .any(|value| value.variable as usize >= program.variables.len())
        {
            return Err(SnapshotError::Malformed("program address or variable id"));
        }
        if snapshot.current_function.is_some_and(|function| {
            !(function_contains_pc(&program, function, snapshot.pc)
                || snapshot.halted && function_ends_at_pc(&program, function, snapshot.pc))
        }) || snapshot.call_stack.iter().any(|frame| {
            frame.function.is_some_and(|function| {
                !function_contains_return_pc(&program, function, frame.return_pc)
            })
        }) {
            return Err(SnapshotError::Malformed("program counter"));
        }
        let mut references = HashMap::with_capacity(snapshot.reference_bindings.len());
        let mut reference_storages = HashMap::with_capacity(snapshot.reference_storages.len());
        if snapshot.reference_storages.len() > MAX_REFERENCE_STORAGES
            || snapshot.reference_storages.iter().any(|storage| {
                storage.id == 0
                    || reference_storages
                        .insert(storage.id, &storage.state)
                        .is_some()
            })
        {
            return Err(SnapshotError::Malformed("reference storage"));
        }
        if snapshot.reference_storages.iter().any(|storage| {
            storage.state.storage.is_some()
                || storage.state.reference_storage.is_some()
                || storage.state.reference.is_some()
                || program
                    .variable_layouts
                    .get(storage.state.variable as usize)
                    .is_none_or(|layout| {
                        !layout.dynamic
                            || layout.reference
                            || layout.character
                            || layout.constant
                            || layout.computed != ComputedVariable::None
                            || layout.dimensions.is_empty()
                    })
                || validate_frame_variable_state(
                    &snapshot,
                    &program,
                    &storage.state,
                    &reference_storages,
                    true,
                    &metadata.for_step_variables,
                )
                .is_err()
        }) {
            return Err(SnapshotError::Malformed("reference storage"));
        }
        let storage_bindings = snapshot
            .reference_storage_bindings
            .iter()
            .map(|binding| (binding.variable, binding.storage))
            .collect::<HashMap<_, _>>();
        if storage_bindings.len() != snapshot.reference_storage_bindings.len()
            || storage_bindings
                .values()
                .any(|storage| !reference_storages.contains_key(storage))
        {
            return Err(SnapshotError::Malformed("reference storage binding"));
        }
        if snapshot.reference_bindings.iter().any(|binding| {
            binding.variable as usize >= program.variables.len()
                || binding.target as usize >= program.variables.len()
                || (!storage_bindings.contains_key(&binding.variable)
                    && !reference_binding_valid(&program, binding.variable, binding.target))
                || references.insert(binding.variable, binding).is_some()
        }) {
            return Err(SnapshotError::Malformed("reference binding"));
        }
        if snapshot.reference_storage_bindings.iter().any(|binding| {
            references.get(&binding.variable).is_none_or(|reference| {
                let Some(reference_layout) =
                    program.variable_layouts.get(reference.variable as usize)
                else {
                    return true;
                };
                let Some(storage) = reference_storages.get(&binding.storage) else {
                    return true;
                };
                let Some(source_layout) = program.variable_layouts.get(storage.variable as usize)
                else {
                    return true;
                };
                !reference_layout.reference
                    || source_layout.character
                    || source_layout.constant
                    || source_layout.computed != ComputedVariable::None
                    || source_layout.dimensions.is_empty()
                    || reference_layout.value_type != source_layout.value_type
                    || reference_layout.dimensions.len() != source_layout.dimensions.len()
            })
        }) {
            return Err(SnapshotError::Malformed("reference storage binding"));
        }
        for (variable, (layout, values)) in program
            .variable_layouts
            .iter()
            .zip(&snapshot.dense_variables)
            .enumerate()
        {
            let dense = !layout.character && !layout.reference && !layout.dimensions.is_empty();
            let expected = layout
                .dimensions
                .iter()
                .try_fold(1_usize, |size, value| size.checked_mul(*value as usize));
            let actual = values.as_ref().map_or(0, Vec::len);
            let invalid = if !dense {
                values.is_some()
            } else if layout.dynamic {
                false
            } else {
                values
                    .as_ref()
                    .is_some_and(|values| expected != Some(values.len()))
            };
            if invalid {
                return Err(SnapshotError::DenseVariableLayout {
                    variable: program.variables[variable].clone(),
                    expected: expected.unwrap_or_default(),
                    actual,
                });
            }
            if values.as_ref().is_some_and(|values| {
                values
                    .iter()
                    .any(|value| !value_matches_layout(value, layout))
            }) {
                return Err(SnapshotError::Malformed("dense variable"));
            }
        }
        validate_snapshot_variables(&snapshot, &program, &metadata.for_step_variables)?;
        if snapshot
            .call_stack
            .iter()
            .flat_map(|frame| &frame.frame_state)
            .any(|state| {
                state.variable as usize >= program.variables.len()
                    || state
                        .storage
                        .is_some_and(|storage| !reference_storages.contains_key(&storage))
                    || state
                        .reference_storage
                        .is_some_and(|storage| !reference_storages.contains_key(&storage))
                    || state.reference.is_some_and(|target| {
                        target as usize >= program.variables.len()
                            || state.reference_storage.is_none()
                                && !reference_binding_valid(&program, state.variable, target)
                    })
            })
            || (snapshot.halted && snapshot.waiting.is_some())
            || (snapshot
                .host_wait
                .as_ref()
                .is_some_and(|wait| wait.continuation.is_expression())
                && snapshot.pending_expressions.is_empty())
            || (snapshot.halted && !snapshot.pending_expressions.is_empty())
            || (snapshot.halted
                && snapshot.pending_event.as_ref().is_some_and(|event| {
                    !matches!(event, VmEvent::Fault { .. } | VmEvent::Quit { .. })
                }))
            || !matches!(snapshot.alignment.as_str(), "LEFT" | "CENTER" | "RIGHT")
            || snapshot.kana_mode > 3
            || snapshot.font_style > 15
            || snapshot.tooltip.foreground > 0xff_ffff
            || snapshot.tooltip.background > 0xff_ffff
            || snapshot.tooltip.delay > i32::MAX as u32
            || snapshot.tooltip.duration > i16::MAX as u32
            || snapshot.macro_message_skip && snapshot.macro_message_skip_stop_pending
            || snapshot.waiting.as_ref().is_some_and(|wait| {
                matches!(wait.kind, InputKind::Integer | InputKind::String)
                    && wait.input_site.is_none()
            })
            || (snapshot.system_input && snapshot.waiting.is_none())
            || (snapshot.system_input && !system_input_owner_valid(&snapshot))
            || snapshot.default_title.is_some()
                && (program.entry.is_some()
                    || snapshot.system_phase != RuntimePhase::Title
                    || snapshot.save_game.is_some())
            || snapshot
                .save_game
                .as_ref()
                .is_some_and(|task| task.opening && snapshot.system_phase != RuntimePhase::Title)
            || usize::from(snapshot.shop_task.is_some())
                + usize::from(snapshot.ablup_task.is_some())
                + usize::from(snapshot.train_task.is_some())
                > 1
            || snapshot.shop_task.as_ref().is_some_and(|task| {
                snapshot.system_phase != RuntimePhase::Shop
                    && !(snapshot.system_phase == RuntimePhase::Loading
                        && task.stage == ShopStage::WaitPostLoad)
            })
            || snapshot
                .ablup_task
                .as_ref()
                .is_some_and(|_| snapshot.system_phase != RuntimePhase::Ablup)
            || snapshot
                .train_task
                .as_ref()
                .is_some_and(|_| snapshot.system_phase != RuntimePhase::Train)
        {
            return Err(SnapshotError::Malformed("call or input state"));
        }
        if !snapshot.rng.is_valid() {
            return Err(SnapshotError::Malformed("RNG state"));
        }
        let variable_ids = metadata.variable_ids.clone();
        let mut dynamic_strings = metadata.dynamic_strings.clone();
        let offset = if snapshot.runtime_string_base.is_some() {
            0
        } else {
            program.strings.len()
        };
        let dynamic_values = snapshot.runtime_strings.iter().skip(offset);
        for value in dynamic_values {
            dynamic_strings.intern(value);
        }
        let character_templates_by_no = metadata.character_templates_by_no.clone();
        let character_templates_by_csv_no = metadata.character_templates_by_csv_no.clone();
        for state in snapshot
            .call_stack
            .iter_mut()
            .flat_map(|frame| &mut frame.frame_state)
        {
            if state.dense_dirty.is_none()
                && let Some(values) = &state.dense
                && let Some(layout) = program.variable_layouts.get(state.variable as usize)
            {
                let default = default_value(layout);
                state.dense_dirty = Some(values.iter().map(|value| *value != default).collect());
            }
            if state.dense_dirty_indices.is_none() {
                state.dense_dirty_indices = state.dense_dirty.as_ref().map(|dirty| {
                    dirty
                        .iter()
                        .enumerate()
                        .filter_map(|(index, flag)| flag.then_some(index))
                        .collect()
                });
            }
        }
        validate_frame_state(
            &snapshot,
            &program,
            &metadata.frame_global_variables,
            &metadata.function_frame_variables,
            &metadata.for_step_variables,
        )?;
        let waiting = snapshot.waiting.take();
        let dense_dirty = snapshot
            .dense_variables
            .iter()
            .enumerate()
            .map(|(variable, values)| {
                let values = values.as_ref()?;
                let default = program
                    .variable_layouts
                    .get(variable)
                    .map(default_value)
                    .unwrap_or_default();
                Some(values.iter().map(|value| *value != default).collect())
            })
            .collect::<Vec<Option<Vec<bool>>>>();
        let dense_dirty_indices = vec![None; dense_dirty.len()];
        let mut indexed_variables = snapshot
            .indexed_variables
            .into_iter()
            .map(|value| ((value.variable, value.indices), value.value))
            .collect::<SparseVariables>();
        let character_variables = indexed_variables
            .variable_ids()
            .filter(|variable| {
                program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| layout.character)
            })
            .collect::<Vec<_>>();
        for variable in character_variables {
            indexed_variables.index_characters(variable);
        }
        let sparse_variable_ids = indexed_variables.variable_ids().collect();
        let sparse_defaults = snapshot
            .sparse_defaults
            .iter()
            .map(|entry| {
                (
                    entry.variable,
                    entry.indices.clone(),
                    entry.dimensions.clone(),
                    entry.value.clone(),
                )
            })
            .collect::<SparseDefaults>();
        let executed_functions = snapshot.executed_functions;
        let executed_builtins = snapshot.executed_builtins;
        let planned_dense_lengths = &metadata.frame_dense_lengths;
        let frame_dense_lengths = snapshot
            .dense_variables
            .iter()
            .enumerate()
            .map(|(variable, values)| {
                values
                    .as_ref()
                    .map(Vec::len)
                    .or_else(|| planned_dense_lengths.get(variable).copied().flatten())
            })
            .collect::<Vec<_>>();
        let frame_dense_lengths = if frame_dense_lengths
            .iter()
            .zip(metadata.frame_dense_lengths.iter())
            .all(|(actual, planned)| actual == planned)
        {
            metadata.frame_dense_lengths.clone()
        } else {
            Arc::new(frame_dense_lengths)
        };
        let next_reference_storage = snapshot
            .reference_storages
            .iter()
            .map(|storage| storage.id)
            .max()
            .unwrap_or_default()
            .wrapping_add(1)
            .max(1);
        let active_xml_ids = snapshot
            .xml_document_ids
            .values()
            .copied()
            .collect::<HashSet<_>>();
        let xml_live_arenas = snapshot
            .xml_arenas
            .iter()
            .filter(|(id, arena)| active_xml_ids.contains(id) && arena.requires_live_state())
            .map(|(id, _)| *id)
            .collect();
        let xml_cleanup_pending = snapshot
            .xml_document_ids
            .iter()
            .map(|(name, id)| (*id, name.clone()))
            .chain(
                snapshot
                    .xml_retired_documents
                    .iter()
                    .map(|(id, (name, _))| (*id, name.clone())),
            )
            .collect();
        let font_explicit = snapshot
            .font_explicit
            .unwrap_or(snapshot.font_name != program.project_config.font_name);
        Ok(Self {
            snapshot_program_id: snapshot.program_id,
            #[cfg(all(feature = "vm-jit", target_arch = "wasm32"))]
            jit: Default::default(),
            #[cfg(feature = "vm-profile")]
            profile: Default::default(),
            data_table_append_allocation: None,
            data_table_append_allocation_lru: Vec::new(),
            data_table_index_cache: None,
            data_table_index_cache_lru: Vec::new(),
            data_table_sibling_cache: None,
            map_allocation: None,
            xml_query_cache: Vec::new(),
            xml_live_arenas,
            xml_cleanup_pending,
            program,
            metadata: metadata.clone(),
            host_initial_values,
            data: super::VmDataState {
                variables: snapshot.variables,
                dense_variables: snapshot.dense_variables,
                dense_dirty,
                dense_dirty_indices,
                frame_dense_lengths,
                indexed_variables,
                sparse_defaults,
                sparse_variable_ids,
                reference_bindings: snapshot
                    .reference_bindings
                    .into_iter()
                    .map(|binding| (binding.variable, binding.target))
                    .collect(),
                reference_storages: snapshot
                    .reference_storages
                    .into_iter()
                    .map(|storage| (storage.id, LiveReferenceStorage::new(storage.state)))
                    .collect(),
                reference_storage_bindings: snapshot
                    .reference_storage_bindings
                    .into_iter()
                    .map(|binding| (binding.variable, binding.storage))
                    .collect(),
                next_reference_storage,
                character_count: snapshot.character_count,
                string_maps: snapshot.string_maps,
                string_map_generations: snapshot.string_map_generations,
                string_map_next_generation: snapshot.string_map_next_generation,
                retired_string_maps: snapshot.retired_string_maps,
                xml_documents: snapshot.xml_documents,
                xml_document_ids: snapshot.xml_document_ids,
                xml_document_next_id: snapshot.xml_document_next_id,
                xml_retired_documents: snapshot.xml_retired_documents,
                xml_arenas: snapshot.xml_arenas,
                data_tables: snapshot.data_tables,
                data_table_generations: snapshot.data_table_generations,
                data_table_next_generation: snapshot.data_table_next_generation,
                retired_data_tables: snapshot.retired_data_tables,
                translation_memory: snapshot.translation_memory,
                rng: snapshot.rng,
            },
            frame_dense_spares: super::frame::FrameDenseSpares::new(
                &metadata.frame_global_variables,
            ),
            frame_state_spares: Vec::new(),
            pc: snapshot.pc,
            current_function: snapshot.current_function,
            call_stack: snapshot.call_stack,
            output: OutputTransaction::restore(snapshot.output),
            startup_output_pending: snapshot.startup_output_pending,
            startup_phase: snapshot.startup_phase,
            startup_report_line_count: snapshot.startup_report_line_count,
            pending_event: snapshot.pending_event,
            pending_begin: snapshot.pending_begin,
            pending_expressions: snapshot.pending_expressions,
            active_receiver_generations: Vec::new(),
            active_sprite_generations: Vec::new(),
            active_xml_arena_bytes: Vec::new(),
            active_data_table_row_captures: Vec::new(),
            data_table_row_captures: snapshot.data_table_row_captures,
            next_data_table_row_capture: snapshot.next_data_table_row_capture,
            completed_expression_frame_call: None,
            input: InputState::restore(waiting, snapshot.input_generation),
            input_generation_projection: None,
            system_input: snapshot.system_input,
            host_wait: snapshot.host_wait,
            pending_sprite_generation: snapshot.pending_sprite_generation,
            host_generation: snapshot.host_generation,
            host_generation_projection: None,
            save_game: snapshot.save_game,
            default_title: snapshot.default_title,
            system_phase: snapshot.system_phase,
            shop_task: snapshot.shop_task,
            ablup_task: snapshot.ablup_task,
            train_control: snapshot.train_control,
            train_task: snapshot.train_task,
            halted: snapshot.halted,
            result: snapshot.result,
            function_result: snapshot.function_result,
            skip_display: snapshot.skip_display,
            message_skip: snapshot.message_skip,
            macro_message_skip: snapshot.macro_message_skip,
            macro_message_skip_stop_pending: snapshot.macro_message_skip_stop_pending,
            animation_interval_ms: snapshot.animation_interval_ms,
            no_skip_depth: snapshot.no_skip_depth,
            alignment: snapshot.alignment,
            kana_mode: snapshot.kana_mode,
            font_name: snapshot.font_name,
            font_explicit,
            font_style: snapshot.font_style,
            foreground_color: snapshot.foreground_color,
            background_color: snapshot.background_color,
            tooltip: snapshot.tooltip,
            flow_input: snapshot.flow_input,
            hotkey_state: snapshot.hotkey_state,
            line_count: snapshot.line_count,
            is_timeout: snapshot.is_timeout,
            character_templates_by_no,
            character_templates_by_csv_no,
            data_table_query_cache: HashMap::new(),
            function_ids: metadata.function_ids.clone(),
            dynamic_function_ids: NameMap::default(),
            dynamic_function_cache_bytes: 0,
            variable_ids,
            frame_global_variables: metadata.frame_global_variables.clone(),
            function_frame_variables: metadata.function_frame_variables.clone(),
            frame_global_initializers: metadata.frame_global_initializers.clone(),
            function_frame_initializers: metadata.function_frame_initializers.clone(),
            dynamic_variables: metadata.dynamic_variables.clone(),
            dynamic_strings,
            dynamic_index_names: metadata.dynamic_index_names.clone(),
            dynamic_targets: HashMap::new(),
            dynamic_target_count: 0,
            dynamic_target_candidates: Vec::new(),
            dynamic_expressions: HashMap::new(),
            dynamic_forms: HashMap::new(),
            regex_cache: HashMap::new(),
            array_find_cache: HashMap::new(),
            array_find_cache_entries: 0,
            array_find_cache_bytes: 0,
            approximations: snapshot.approximations,
            executed_functions,
            executed_builtins,
            instruction_builtins: metadata.instruction_builtins.clone(),
            debugger: None,
        })
    }

    pub fn prepare_snapshot(&self, mut snapshot: VmSnapshot) -> Result<Self, SnapshotError> {
        validate_snapshot_restore_integrity(&snapshot)?;
        let logical_input_generation = snapshot.input_generation;
        let logical_host_generation = snapshot.host_generation;
        rebase_snapshot_generations(&mut snapshot, self.input.generation(), self.host_generation);
        let mut restored = Self::restore_with_metadata(
            self.program.clone(),
            snapshot,
            Some(self.metadata.clone()),
        )?;
        if restored.input.generation() != logical_input_generation {
            restored.input_generation_projection = Some(GenerationProjection {
                actual: restored.input.generation(),
                logical: logical_input_generation,
            });
        }
        if restored.host_generation != logical_host_generation {
            restored.host_generation_projection = Some(GenerationProjection {
                actual: restored.host_generation,
                logical: logical_host_generation,
            });
        }
        Ok(restored)
    }

    pub fn apply_snapshot(&mut self, snapshot: VmSnapshot) -> Result<(), SnapshotError> {
        *self = self.prepare_snapshot(snapshot)?;
        Ok(())
    }

    pub fn restore_event(&self) -> Option<VmEvent> {
        self.pending_event
            .clone()
            .or_else(|| self.input.waiting().map(InputWait::event))
            .or_else(|| self.host_wait.as_ref().map(HostWait::event))
            .or_else(|| self.paused_debug_event())
            .or_else(|| {
                self.halted.then_some(VmEvent::Halt {
                    result: self.result,
                })
            })
    }

    pub fn hot_reload(&mut self, program: impl Into<Arc<Program>>) -> Result<(), HotReloadError> {
        *self = self.prepare_hot_reload(program)?;
        Ok(())
    }

    pub fn prepare_hot_reload(
        &self,
        program: impl Into<Arc<Program>>,
    ) -> Result<Self, HotReloadError> {
        let program = program.into();
        if (!self.halted && self.input.waiting().is_none())
            || self.host_wait.is_some()
            || !self.pending_expressions.is_empty()
        {
            return Err(HotReloadError::Unstable);
        }
        let issues = ProgramLayout::from(self.program.as_ref())
            .compare(&ProgramLayout::from(program.as_ref()));
        if !issues.is_empty() {
            return Err(HotReloadError::Layout(issues));
        }

        let same_strings = self.program.strings == program.strings;
        if let Some(function) = crate::vm::reload_mapping::reload_initialized_loop_conflict(
            &self.program,
            &program,
            &self.data.variables,
            &self.call_stack,
            same_strings,
        ) {
            return Err(HotReloadError::ProgramCounter {
                kind: "loop",
                function,
            });
        }
        let breakpoints = self.configured_debugger_breakpoints();
        let input_generation_projection = self.input_generation_projection;
        let host_generation_projection = self.host_generation_projection;
        let mut new_pc = self.pc;
        let mut mapped_returns = Vec::new();
        let mut mapped = HashMap::new();
        let mut unchanged_code = HashMap::new();
        let mut map = |function, pc| {
            *mapped.entry((function, pc)).or_insert_with(|| {
                map_program_counter(
                    &self.program,
                    &program,
                    function,
                    pc,
                    same_strings,
                    &mut unchanged_code,
                )
            })
        };
        if let Some(function) = self.current_function {
            let original_pc = self.pc;
            let mapped_pc = map(function, original_pc).ok_or(HotReloadError::ProgramCounter {
                kind: "current",
                function,
            })?;
            if !crate::vm::reload_mapping::reload_loop_context_matches(
                &self.program,
                &program,
                function,
                original_pc,
                mapped_pc,
                same_strings,
            ) {
                return Err(HotReloadError::ProgramCounter {
                    kind: "loop",
                    function,
                });
            }
            new_pc = mapped_pc;
        }
        for (index, frame) in self.call_stack.iter().enumerate() {
            let Some(function) = frame.function else {
                continue;
            };
            let original_pc = frame.return_pc;
            let mapped_pc = map(function, original_pc).ok_or(HotReloadError::ProgramCounter {
                kind: "return",
                function,
            })?;
            if !crate::vm::reload_mapping::reload_loop_context_matches(
                &self.program,
                &program,
                function,
                original_pc,
                mapped_pc,
                same_strings,
            ) {
                return Err(HotReloadError::ProgramCounter {
                    kind: "loop",
                    function,
                });
            }
            mapped_returns.push((index, mapped_pc));
        }
        let metadata = Arc::new(RuntimeMetadata::new(&program));
        let mut snapshot =
            self.snapshot_projected(false, false, Some(metadata.compatibility(&program)));
        snapshot.pc = new_pc;
        for (index, pc) in mapped_returns {
            snapshot.call_stack[index].return_pc = pc;
        }
        if !snapshot.system_input
            && let Some(wait) = &mut snapshot.waiting
            && matches!(wait.kind, InputKind::Integer | InputKind::String)
        {
            wait.input_site = snapshot
                .current_function
                .map(|function| format!("script:{function}:{}", snapshot.pc));
        }
        snapshot.program_id = program.program_id;
        snapshot.runtime_strings.clone_from(&program.strings);
        let mut restored = Self::restore_with_metadata(program, snapshot, Some(metadata))?;
        if !breakpoints.is_empty() {
            restored.configure_debugger(breakpoints);
        }
        restored.input_generation_projection = input_generation_projection;
        restored.host_generation_projection = host_generation_projection;
        Ok(restored)
    }
    pub fn snapshot(&self) -> VmSnapshot {
        self.snapshot_projected(true, false, None)
    }

    pub fn snapshot_compact(&self) -> VmSnapshot {
        self.snapshot_projected(true, true, None)
    }

    pub fn snapshot_view(&self) -> impl Serialize + '_ {
        view::SnapshotView(self)
    }

    fn omit_dynamic_strings_for_snapshot(&self) -> bool {
        self.pending_expressions.is_empty()
            && self
                .dynamic_strings
                .iter_values()
                .skip(self.program.strings.len())
                .try_fold(0_usize, |total, value| total.checked_add(value.len()))
                .is_none_or(|bytes| bytes > persistence::MAX_SNAPSHOT_RUNTIME_STRING_BYTES)
    }

    fn snapshot_waits(&self, project_generations: bool) -> SnapshotWaits {
        let mut waiting = self.input.waiting().cloned();
        let mut host_wait = self.host_wait.clone();
        let mut pending_event = self.pending_event.clone();
        let input_generation = if project_generations {
            self.input_generation_projection
                .map_or(self.input.generation(), |projection| {
                    projection.project(self.input.generation())
                })
        } else {
            self.input.generation()
        };
        if let Some(wait) = &mut waiting {
            wait.generation = input_generation;
        }
        let host_generation = if project_generations {
            self.host_generation_projection
                .map_or(self.host_generation, |projection| {
                    projection.project(self.host_generation)
                })
        } else {
            self.host_generation
        };
        if let Some(wait) = &mut host_wait {
            wait.id = host_generation;
            if matches!(pending_event, Some(VmEvent::HostRequest { .. })) {
                pending_event = Some(wait.event());
            }
        }
        SnapshotWaits {
            waiting,
            input_generation,
            host_wait,
            host_generation,
            pending_event,
        }
    }

    fn snapshot_projected(
        &self,
        project_generations: bool,
        compact_strings: bool,
        compatibility: Option<&ContinuationCompatibility>,
    ) -> VmSnapshot {
        let (referenced_maps, referenced_tables) = self.receiver_generation_references();
        let SnapshotWaits {
            waiting,
            input_generation,
            host_wait,
            host_generation,
            pending_event,
        } = self.snapshot_waits(project_generations);
        let variable_count = self.data.variables.len();
        let mut snapshot = VmSnapshot {
            version: SNAPSHOT_VERSION,
            program_id: if project_generations {
                self.snapshot_program_id
            } else {
                self.program.program_id
            },
            continuation_compatibility: compatibility
                .unwrap_or_else(|| self.metadata.compatibility(&self.program))
                .clone(),
            host_initial_values: {
                let mut values = self
                    .host_initial_values
                    .iter()
                    .map(|(variable, value)| HostInitialValue {
                        variable: *variable,
                        value: value.clone(),
                    })
                    .collect::<Vec<_>>();
                values.sort_unstable_by_key(|value| value.variable);
                values
            },
            pc: self.pc,
            current_function: self.current_function,
            variables: self.data.variables[..variable_count].to_vec(),
            dense_variables: self.data.dense_variables[..variable_count].to_vec(),
            indexed_variables: self
                .data
                .indexed_variables
                .iter()
                .map(|(variable, indices, value)| IndexedValue {
                    variable,
                    indices: indices.to_vec(),
                    value: value.clone(),
                })
                .collect(),
            sparse_defaults: self
                .data
                .sparse_defaults
                .iter()
                .map(|(variable, indices, dimensions, value)| SparseDefault {
                    variable,
                    indices: indices.into_iter().collect(),
                    dimensions: dimensions.to_vec(),
                    value: value.clone(),
                })
                .collect(),
            reference_bindings: self
                .data
                .reference_bindings
                .iter()
                .map(|(variable, target)| ReferenceBinding {
                    variable: *variable,
                    target: *target,
                })
                .collect(),
            reference_storage_bindings: self
                .data
                .reference_storage_bindings
                .iter()
                .map(|(variable, storage)| ReferenceStorageBinding {
                    variable: *variable,
                    storage: *storage,
                })
                .collect(),
            reference_storages: self
                .data
                .reference_storages
                .iter()
                .map(|(id, storage)| ReferenceStorage {
                    id: *id,
                    state: storage.frame.clone(),
                })
                .collect(),
            call_stack: self.call_stack.clone(),
            rng: self.data.rng.clone(),
            output: self.output.snapshot(),
            pending_event,
            pending_begin: self.pending_begin.clone(),
            pending_expressions: self.pending_expressions.clone(),
            runtime_strings: if self.omit_dynamic_strings_for_snapshot() {
                if compact_strings {
                    Vec::new()
                } else {
                    self.program.strings.clone()
                }
            } else if compact_strings {
                self.dynamic_strings
                    .iter_values()
                    .skip(self.program.strings.len())
                    .cloned()
                    .collect()
            } else {
                self.dynamic_strings.iter_values().cloned().collect()
            },
            runtime_string_base: compact_strings.then(|| RuntimeStringBase {
                len: self.metadata.runtime_string_base.len,
                digest: self.metadata.runtime_string_base.digest,
            }),
            waiting,
            input_generation,
            system_input: self.system_input,
            host_wait,
            host_generation,
            pending_sprite_generation: self.pending_sprite_generation,
            save_game: self.save_game.clone(),
            default_title: self.default_title,
            system_phase: self.system_phase,
            shop_task: self.shop_task.clone(),
            ablup_task: self.ablup_task.clone(),
            train_control: self.train_control.clone(),
            train_task: self.train_task.clone(),
            halted: self.halted,
            result: self.result,
            function_result: self.function_result.clone(),
            skip_display: self.skip_display,
            message_skip: self.message_skip,
            macro_message_skip: self.macro_message_skip,
            macro_message_skip_stop_pending: self.macro_message_skip_stop_pending,
            animation_interval_ms: self.animation_interval_ms,
            no_skip_depth: self.no_skip_depth,
            alignment: self.alignment.clone(),
            kana_mode: self.kana_mode,
            font_name: self.font_name.clone(),
            font_explicit: Some(self.font_explicit),
            font_style: self.font_style,
            foreground_color: self.foreground_color,
            background_color: self.background_color,
            tooltip: self.tooltip.clone(),
            flow_input: self.flow_input.clone(),
            hotkey_state: self.hotkey_state.clone(),
            line_count: self.line_count,
            is_timeout: self.is_timeout,
            character_count: self.data.character_count,
            string_maps: self.data.string_maps.clone(),
            string_map_generations: self.data.string_map_generations.clone(),
            string_map_next_generation: self.data.string_map_next_generation,
            retired_string_maps: self
                .data
                .retired_string_maps
                .iter()
                .filter(|(generation, _)| referenced_maps.contains(*generation))
                .map(|(generation, map)| (*generation, map.clone()))
                .collect(),
            xml_documents: self.data.xml_documents.clone(),
            xml_document_ids: self.data.xml_document_ids.clone(),
            xml_document_next_id: self.data.xml_document_next_id,
            xml_retired_documents: self.data.xml_retired_documents.clone(),
            xml_arenas: self.data.xml_arenas.clone(),
            data_tables: self.data.data_tables.clone(),
            data_table_generations: self.data.data_table_generations.clone(),
            data_table_next_generation: self.data.data_table_next_generation,
            retired_data_tables: self
                .data
                .retired_data_tables
                .iter()
                .filter(|(generation, _)| referenced_tables.contains(*generation))
                .map(|(generation, table)| (*generation, table.clone()))
                .collect(),
            translation_memory: self.data.translation_memory.clone(),
            approximations: self.approximations.clone(),
            executed_functions: self.executed_functions.clone(),
            executed_builtins: self.executed_builtins.clone(),
            startup_output_pending: self.startup_output_pending,
            startup_phase: self.startup_phase,
            startup_report_line_count: self.startup_report_line_count,
            data_table_row_captures: self.data_table_row_captures.clone(),
            next_data_table_row_capture: self.next_data_table_row_capture,
        };
        if compact_strings {
            snapshot.indexed_variables.sort_unstable_by(|a, b| {
                a.variable
                    .cmp(&b.variable)
                    .then_with(|| a.indices.cmp(&b.indices))
            });
            snapshot.sparse_defaults.sort_by(|a, b| {
                a.variable
                    .cmp(&b.variable)
                    .then_with(|| a.indices.cmp(&b.indices))
            });
            snapshot
                .reference_bindings
                .sort_unstable_by_key(|binding| binding.variable);
            snapshot
                .reference_storage_bindings
                .sort_unstable_by_key(|binding| binding.variable);
            snapshot
                .reference_storages
                .sort_unstable_by_key(|storage| storage.id);
            for state in snapshot
                .call_stack
                .iter_mut()
                .flat_map(|frame| &mut frame.frame_state)
                .chain(
                    snapshot
                        .reference_storages
                        .iter_mut()
                        .map(|storage| &mut storage.state),
                )
            {
                state.sparse.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            }
        } else {
            sort_lazy_array_state(&mut snapshot, &self.data.frame_dense_lengths);
        }
        compact_default_dense_state(&mut snapshot, &self.program);
        snapshot
    }
}

fn system_input_owner_valid(snapshot: &VmSnapshot) -> bool {
    let Some(wait) = snapshot.waiting.as_ref() else {
        return false;
    };
    let kind = if snapshot.flow_input.string_mode {
        InputKind::String
    } else {
        InputKind::Integer
    };
    let site = if matches!(snapshot.default_title, Some(DefaultTitleStage::Select)) {
        Some("system:title-select")
    } else if let Some(task) = &snapshot.save_game {
        match task.stage {
            SaveGameStage::Select => Some("system:save-select"),
            SaveGameStage::Overwrite => Some("system:save-overwrite"),
            _ => None,
        }
    } else if snapshot
        .shop_task
        .as_ref()
        .is_some_and(|task| task.stage == ShopStage::DispatchInput)
    {
        Some("system:shop-select")
    } else if snapshot
        .ablup_task
        .as_ref()
        .is_some_and(|task| task.stage == AblupStage::DispatchInput)
    {
        Some("system:ablup-select")
    } else if snapshot
        .train_task
        .as_ref()
        .is_some_and(|task| task.stage == TrainStage::DispatchInput)
    {
        Some("system:train-select")
    } else {
        None
    };
    wait.kind == kind && site.is_some() && wait.input_site.as_deref() == site
}

fn sort_lazy_array_state(snapshot: &mut VmSnapshot, dense_lengths: &[Option<usize>]) {
    let eligible = |variable: VariableId| {
        dense_lengths
            .get(variable as usize)
            .is_some_and(Option::is_some)
    };
    let mut entries = snapshot
        .indexed_variables
        .extract_if(.., |entry| eligible(entry.variable))
        .collect::<Vec<_>>();
    entries.sort_unstable_by(|left, right| {
        left.variable
            .cmp(&right.variable)
            .then_with(|| left.indices.cmp(&right.indices))
    });
    snapshot.indexed_variables.extend(entries);
    for state in snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
    {
        if state.dense.is_none() && eligible(state.variable) {
            state
                .sparse
                .sort_unstable_by(|left, right| left.0.cmp(&right.0));
        }
    }
}

fn compact_default_dense_state(snapshot: &mut VmSnapshot, program: &Program) {
    let compacted = view::compacted_variables(
        &snapshot.dense_variables,
        &snapshot.call_stack,
        snapshot
            .reference_storages
            .iter()
            .map(|storage| &storage.state),
        snapshot
            .indexed_variables
            .iter()
            .map(|value| value.variable),
        program,
    );
    snapshot.sparse_defaults.retain(|entry| {
        !compacted.contains(&entry.variable)
            || snapshot.dense_variables[entry.variable as usize].is_none()
    });
    for &variable in &compacted {
        if snapshot.dense_variables[variable as usize].is_some() {
            snapshot.variables[variable as usize] =
                default_value(&program.variable_layouts[variable as usize]);
        }
        snapshot.dense_variables[variable as usize] = None;
    }
    for state in snapshot
        .call_stack
        .iter_mut()
        .flat_map(|frame| &mut frame.frame_state)
        .chain(
            snapshot
                .reference_storages
                .iter_mut()
                .map(|storage| &mut storage.state),
        )
    {
        if compacted.contains(&state.variable) {
            state.dense = None;
            state.dense_dirty = None;
            state.dense_dirty_indices = None;
        }
    }
}
