use super::*;

impl Vm {
    pub fn save_document(&self, description: String) -> Result<SaveDocument, SaveError> {
        self.check_save_array_budget(self.data.character_count as usize, true, None)?;
        let mut variables = self
            .program
            .variable_layouts
            .iter()
            .enumerate()
            .filter(|(variable, layout)| {
                save_layout(layout, false)
                    && self
                        .program
                        .project_config
                        .variable_name_key(&self.program.variables[*variable])
                        != "SAVEDATA_TEXT"
            })
            .map(|(variable, layout)| SaveEntry {
                key: self.program.variables[variable].clone(),
                value: self.save_payload(variable as VariableId, layout, None),
            })
            .collect::<Vec<_>>();
        variables.extend(self.extended_save_entries(
            &self.program.extended_data.save_maps,
            &self.program.extended_data.save_xmls,
            &self.program.extended_data.save_data_tables,
        )?);
        let characters = self.character_entries(0..self.data.character_count, true);
        let user_character_variables = self.user_character_variables();
        Ok(SaveDocument {
            legacy_text: false,
            code: self.integer_variable("GAMEBASE_GAMECODE"),
            version: self.integer_variable("GAMEBASE_VERSION"),
            description,
            characters,
            variables,
            user_character_variables,
        })
    }

    pub(in crate::vm) fn check_character_save_array_budget(
        &self,
        slots: &[u32],
    ) -> Result<(), SaveError> {
        self.check_save_array_budget(slots.len(), false, Some(slots))
    }

    fn check_save_array_budget(
        &self,
        character_count: usize,
        include_variables: bool,
        slots: Option<&[u32]>,
    ) -> Result<(), SaveError> {
        let mut elements = 0usize;
        let mut allocation = 0usize;
        let mut entries = 0usize;
        let mut variable_entries = 0usize;
        let mut character_entries = 0usize;
        let mut dense_by_variable = vec![false; self.program.variable_layouts.len()];
        for (variable, layout) in self.program.variable_layouts.iter().enumerate() {
            if !(save_layout(layout, true) || (include_variables && save_layout(layout, false))) {
                continue;
            }
            if !layout.character
                && self
                    .program
                    .project_config
                    .variable_name_key(&self.program.variables[variable])
                    == "SAVEDATA_TEXT"
            {
                continue;
            }
            let count = if layout.character { character_count } else { 1 };
            entries = entries.saturating_add(count);
            if layout.character {
                if character_count > 0 {
                    character_entries += 1;
                }
            } else {
                variable_entries += 1;
            }
            if entries > 1_000_000 || variable_entries > 100_000 || character_entries > 100_000 {
                return Err(SaveError::InvalidEntry {
                    key: self.program.variables[variable].clone(),
                    message: "save entry budget exceeded".into(),
                });
            }
            if layout.dimensions.is_empty() {
                continue;
            }
            let length = crate::save_array_length(&layout.dimensions).unwrap_or(usize::MAX);
            elements = elements.saturating_add(length.saturating_mul(count));
            if !layout.character && self.save_array_is_dense(variable, layout) {
                dense_by_variable[variable] = true;
                let size = match layout.value_type {
                    ValueType::Integer => std::mem::size_of::<i64>(),
                    ValueType::String => std::mem::size_of::<brera_core::EraString>(),
                };
                allocation = allocation.saturating_add(length.saturating_mul(size));
            }
            if elements > crate::MAX_SAVE_ARRAY_TOTAL_ELEMENTS
                || allocation > crate::MAX_SAVE_ARRAY_ALLOCATION_BYTES
            {
                return Err(SaveError::InvalidEntry {
                    key: self.program.variables[variable].clone(),
                    message: "save array budget exceeded".into(),
                });
            }
        }
        let mut stored = 0usize;
        let indexed: Box<dyn Iterator<Item = (VariableId, &[i64], &Value)> + '_> =
            if let Some(slots) = slots {
                Box::new(
                    self.data
                        .indexed_variables
                        .variable_ids()
                        .filter(|variable| {
                            self.program
                                .variable_layouts
                                .get(*variable as usize)
                                .is_some_and(|layout| save_layout(layout, true))
                        })
                        .flat_map(|variable| {
                            slots.iter().flat_map(move |slot| {
                                self.data
                                    .indexed_variables
                                    .character(variable, i64::from(*slot))
                                    .map(move |(indices, value)| (variable, indices, value))
                            })
                        }),
                )
            } else {
                Box::new(self.data.indexed_variables.iter())
            };
        for (variable, all_indices, value) in indexed {
            let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
                continue;
            };
            if layout.dimensions.is_empty() {
                continue;
            }
            let indices = if layout.character && save_layout(layout, true) {
                let Some((&character, indices)) = all_indices.split_first() else {
                    continue;
                };
                let Ok(character) = u32::try_from(character) else {
                    continue;
                };
                if slots.is_none() && character >= character_count as u32 {
                    continue;
                }
                indices
            } else if include_variables
                && save_layout(layout, false)
                && self
                    .program
                    .project_config
                    .variable_name_key(&self.program.variables[variable as usize])
                    != "SAVEDATA_TEXT"
                && !dense_by_variable[variable as usize]
            {
                all_indices
            } else {
                continue;
            };
            if crate::store::flatten_index(&layout.dimensions, indices).is_none() {
                continue;
            }
            let default = default_value(layout);
            let baseline = self
                .data
                .sparse_defaults
                .get(variable, layout.character, all_indices)
                .unwrap_or(&default);
            let (different, size) = match layout.value_type {
                ValueType::Integer => (
                    value.as_int() != baseline.as_int(),
                    std::mem::size_of::<(u32, i64)>(),
                ),
                ValueType::String => {
                    let text = match value {
                        Value::Text(text) => std::borrow::Cow::Borrowed(text),
                        _ => std::borrow::Cow::Owned(value.as_era_string()),
                    };
                    let baseline = match baseline {
                        Value::Text(text) => std::borrow::Cow::Borrowed(text),
                        _ => std::borrow::Cow::Owned(baseline.as_era_string()),
                    };
                    (
                        text != baseline,
                        std::mem::size_of::<(u32, brera_core::EraString)>()
                            .saturating_add(text.utf16_len().saturating_mul(2)),
                    )
                }
            };
            if !different {
                continue;
            }
            stored = stored.saturating_add(1);
            allocation = allocation.saturating_add(size);
            if stored > crate::MAX_SAVE_ARRAY_STORED_VALUES
                || allocation > crate::MAX_SAVE_ARRAY_ALLOCATION_BYTES
            {
                return Err(SaveError::InvalidEntry {
                    key: self.program.variables[variable as usize].clone(),
                    message: "save array budget exceeded".into(),
                });
            }
        }
        Ok(())
    }

    fn save_array_is_dense(&self, variable: usize, layout: &brera_core::VariableLayout) -> bool {
        !self
            .data
            .dense_variables
            .get(variable)
            .is_some_and(Option::is_none)
            || (self
                .data
                .frame_dense_lengths
                .get(variable)
                .is_some_and(Option::is_some)
                && self
                    .sparse_default_ranges(variable as VariableId, None, layout)
                    .is_empty())
    }

    pub fn legacy_save_layout(&self) -> LegacySaveLayout {
        LegacySaveLayout {
            ignore_case: self.program.project_config.runtime_flag("IgnoreCase"),
            fields: self
                .program
                .variable_layouts
                .iter()
                .enumerate()
                .filter(|(variable, layout)| {
                    ((save_layout(layout, false)
                        && self
                            .program
                            .project_config
                            .variable_name_key(&self.program.variables[*variable])
                            != "SAVEDATA_TEXT")
                        || save_layout(layout, true)
                        || global_layout(layout))
                        && layout.dimensions.len() <= 3
                })
                .map(|(variable, layout)| LegacySaveField {
                    name: self.program.variables[variable].clone(),
                    string: layout.value_type == ValueType::String,
                    character: layout.character,
                    dimensions: layout.dimensions.clone(),
                })
                .collect(),
        }
    }

    pub(in crate::vm) fn save_file_path(&self, name: &str) -> String {
        if self.program.project_config.use_save_folder {
            format!("sav/{name}")
        } else {
            name.into()
        }
    }

    pub(in crate::vm) fn text_save_uses_utf8(&self) -> bool {
        self.program.profile == brera_core::CompatibilityProfile::EmuEe
            || self.program.project_config.system_save_in_utf8
    }

    pub(in crate::vm) fn global_document(&self) -> Result<SaveDocument, SaveError> {
        let mut variables = self
            .program
            .variable_layouts
            .iter()
            .enumerate()
            .filter(|(_, layout)| global_layout(layout) && layout.save_data)
            .map(|(variable, layout)| SaveEntry {
                key: self.program.variables[variable].clone(),
                value: self.save_payload(variable as VariableId, layout, None),
            })
            .collect::<Vec<_>>();
        variables.extend(self.extended_save_entries(
            &self.program.extended_data.global_maps,
            &self.program.extended_data.global_xmls,
            &self.program.extended_data.global_data_tables,
        )?);
        Ok(SaveDocument {
            legacy_text: false,
            code: self.integer_variable("GAMEBASE_GAMECODE"),
            version: self.integer_variable("GAMEBASE_VERSION"),
            description: String::new(),
            characters: Vec::new(),
            variables,
            user_character_variables: Vec::new(),
        })
    }

    pub(in crate::vm) fn character_document(
        &self,
        description: String,
        slots: &[u32],
    ) -> SaveDocument {
        let characters = self.character_entries(slots.iter().copied(), true);
        SaveDocument {
            legacy_text: false,
            code: self.integer_variable("GAMEBASE_GAMECODE"),
            version: self.integer_variable("GAMEBASE_VERSION"),
            description,
            characters,
            variables: Vec::new(),
            user_character_variables: self.user_character_variables(),
        }
    }

    fn user_character_variables(&self) -> Vec<String> {
        self.program
            .variable_layouts
            .iter()
            .enumerate()
            .filter(|(variable, layout)| {
                save_layout(layout, true)
                    && brera_core::variable_exact(
                        &self
                            .program
                            .project_config
                            .variable_name_key(&self.program.variables[*variable]),
                    )
                    .is_none()
            })
            .map(|(variable, _)| self.program.variables[variable].clone())
            .collect()
    }

    fn character_entries(
        &self,
        slots: impl Iterator<Item = u32> + Clone,
        save_only: bool,
    ) -> Vec<Vec<SaveEntry>> {
        let selected = self
            .program
            .variable_layouts
            .iter()
            .enumerate()
            .filter(|(_, layout)| {
                if save_only {
                    save_layout(layout, true)
                } else {
                    character_transfer_layout(layout)
                }
            })
            .collect::<Vec<_>>();
        let mut characters = slots
            .clone()
            .map(|slot| {
                selected
                    .iter()
                    .map(|(variable, layout)| SaveEntry {
                        key: self.program.variables[*variable].clone(),
                        value: {
                            let default = default_value(layout);
                            let ranges = self.sparse_default_ranges(
                                *variable as VariableId,
                                Some(slot),
                                layout,
                            );
                            empty_save_payload(layout, default, ranges)
                        },
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for (entry, (variable, layout)) in selected.iter().enumerate() {
            for (position, slot) in slots.clone().enumerate() {
                for (indices, value) in self
                    .data
                    .indexed_variables
                    .character(*variable as VariableId, i64::from(slot))
                {
                    let element_indices = &indices[1..];
                    let flat = if layout.dimensions.is_empty() {
                        element_indices.is_empty().then_some(0)
                    } else {
                        crate::store::flatten_index(&layout.dimensions, element_indices)
                    };
                    if let Some(flat) = flat {
                        set_save_payload(&mut characters[position][entry].value, flat, value);
                    }
                }
            }
        }
        for entries in &mut characters {
            for entry in entries {
                match &mut entry.value {
                    SavePayload::SparseIntArray { values, .. } => {
                        values.sort_unstable_by_key(|(index, _)| *index)
                    }
                    SavePayload::SparseStringArray { values, .. } => {
                        values.sort_unstable_by_key(|(index, _)| *index)
                    }
                    _ => {}
                }
            }
        }
        characters
    }
}
