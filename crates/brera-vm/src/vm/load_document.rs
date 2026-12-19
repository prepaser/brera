use super::*;
use crate::vm::variables::{SPARSE_FIRST_LENGTH, SPARSE_FIRST_NONDEFAULT_LIMIT};

pub(in crate::vm) struct CharacterLoadPolicy {
    user_variable_keys: HashSet<String>,
    has_user_metadata: bool,
}

impl Vm {
    pub fn load_document(&mut self, slot: i64, document: &SaveDocument) -> Result<(), SaveError> {
        let mut tables = self.validate_load_document(document)?;
        let backup = LoadDocumentState::capture(self, true);
        match self.load_document_inner(slot, document, &mut tables) {
            Ok(()) => Ok(()),
            Err(error) => {
                backup.restore(self);
                Err(error)
            }
        }
    }

    fn validate_load_document(
        &self,
        document: &SaveDocument,
    ) -> Result<HashMap<String, DataTable>, SaveError> {
        if document.characters.len() > crate::MAX_CHARACTERS {
            return Err(SaveError::InvalidEntry {
                key: "<characters>".into(),
                message: format!(
                    "character count exceeds the maximum of {}",
                    crate::MAX_CHARACTERS
                ),
            });
        }
        let code = self.integer_variable("GAMEBASE_GAMECODE");
        if document.code != 0 && document.code != code {
            return Err(SaveError::GameCode);
        }
        if !self.save_version_compatible(document.version) {
            let version = self.integer_variable("GAMEBASE_VERSION");
            return Err(SaveError::Version {
                saved: document.version,
                current: version,
            });
        }
        for entry in &document.variables {
            if self.is_save_description_key(&entry.key)
                && !is_extended_payload(&entry.value)
                && !matches!(entry.value, SavePayload::String(_))
            {
                return Err(SaveError::InvalidEntry {
                    key: entry.key.clone(),
                    message: "legacy save metadata must be a scalar string".into(),
                });
            }
        }
        self.validate_typed_entries(&document.variables, false, false, None)?;
        for entries in &document.characters {
            self.validate_typed_entries(entries, true, false, None)?;
        }
        let tables =
            self.validate_extended_entries(&document.variables, ExtendedSaveScope::Slot)?;
        self.validate_unique_save_keys(&document.variables)?;
        for entries in &document.characters {
            self.validate_unique_save_keys(entries)?;
        }
        Ok(tables)
    }

    fn load_document_inner(
        &mut self,
        slot: i64,
        document: &SaveDocument,
        tables: &mut HashMap<String, DataTable>,
    ) -> Result<(), SaveError> {
        self.reset_data_variables().map_err(|event| {
            let message = match event {
                VmEvent::Fault { fault } => format!("{}: {}", fault.code, fault.message),
                _ => "declaration initializer suspended execution".into(),
            };
            SaveError::Initialization(message)
        })?;
        self.data.character_count = document.characters.len() as u32;
        for entry in &document.variables {
            if (!self.is_save_description_key(&entry.key) || is_extended_payload(&entry.value))
                && !self.load_extended_entry(entry, ExtendedSaveScope::Slot, tables)?
            {
                self.load_save_entry_with_text_overlay(entry, None, document.legacy_text);
            }
        }
        for (character, entries) in document.characters.iter().enumerate() {
            for entry in entries {
                self.load_save_entry_with_text_overlay(
                    entry,
                    Some(character as u32),
                    document.legacy_text,
                );
            }
        }
        self.set_named_internal("LASTLOAD_NO", Value::Int(slot));
        self.set_named_internal("LASTLOAD_VERSION", Value::Int(document.version));
        self.set_named_internal("LASTLOAD_TEXT", Value::String(document.description.clone()));
        Ok(())
    }

    pub(in crate::vm) fn extended_save_entries(
        &self,
        maps: &[String],
        xmls: &[String],
        data_tables: &[String],
    ) -> Result<Vec<SaveEntry>, SaveError> {
        let mut entries = Vec::with_capacity(maps.len() + xmls.len() + data_tables.len());
        for name in maps {
            let map_name = brera_core::EraString::from(name.as_str());
            if let Some(map) = self.data.string_maps.get(&map_name) {
                let entry = SaveEntry {
                    key: name.clone(),
                    value: SavePayload::Map(
                        map.iter()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect(),
                    ),
                };
                entries.push(entry);
            }
        }
        for name in xmls {
            if let Some(xml) = self
                .data
                .xml_documents
                .get(&brera_core::EraString::from(name.as_str()))
            {
                let entry = SaveEntry {
                    key: name.clone(),
                    value: SavePayload::Xml(xml.clone()),
                };
                entries.push(entry);
            }
        }
        for name in data_tables {
            if let Some(table) = self
                .data
                .data_tables
                .get(&brera_core::EraString::from(name.as_str()))
            {
                let (schema, data) =
                    data_table_to_xml(name, table).map_err(|error| SaveError::ExtendedData {
                        key: name.clone(),
                        message: error.to_string(),
                    })?;
                let entry = SaveEntry {
                    key: name.clone(),
                    value: SavePayload::DataTable { schema, data },
                };
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    pub(in crate::vm) fn save_payload(
        &self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
    ) -> SavePayload {
        if layout.dimensions.is_empty() {
            let indices = character.map_or_else(Vec::new, |value| vec![i64::from(value)]);
            return match self.get(variable, &indices) {
                Value::Int(value) => SavePayload::Int(*value),
                Value::Text(value) => SavePayload::String(value.clone()),
                Value::Empty => SavePayload::Int(0),
            };
        }
        let Some(length) = crate::save_array_length(&layout.dimensions) else {
            let default = default_value(layout);
            let default_ranges = self.sparse_default_ranges(variable, character, layout);
            return match layout.value_type {
                ValueType::Integer => SavePayload::SparseIntArray {
                    dimensions: layout.dimensions.clone(),
                    default: default.as_int(),
                    default_ranges: default_ranges
                        .iter()
                        .map(|(dimensions, value)| SparseIntDefaultRange {
                            dimensions: dimensions.clone(),
                            value: value.as_int(),
                        })
                        .collect(),
                    values: Vec::new(),
                },
                ValueType::String => SavePayload::SparseStringArray {
                    dimensions: layout.dimensions.clone(),
                    default: default.as_era_string(),
                    default_ranges: default_ranges
                        .iter()
                        .map(|(dimensions, value)| SparseStringDefaultRange {
                            dimensions: dimensions.clone(),
                            value: value.as_era_string(),
                        })
                        .collect(),
                    values: Vec::new(),
                },
            };
        };
        if self
            .data
            .dense_variables
            .get(variable as usize)
            .is_some_and(Option::is_none)
        {
            if self
                .data
                .frame_dense_lengths
                .get(variable as usize)
                .is_some_and(Option::is_some)
                && character.is_none()
                && self
                    .sparse_default_ranges(variable, character, layout)
                    .is_empty()
            {
                return self.lazy_dense_save_payload(variable, layout, length);
            }
            return self.sparse_save_payload(variable, layout, character, length);
        }
        if character.is_none()
            && !layout.character
            && !layout.reference
            && let Some(values) = self
                .data
                .dense_variables
                .get(variable as usize)
                .and_then(Option::as_ref)
                .filter(|values| values.len() == length)
        {
            return match layout.value_type {
                ValueType::Integer => SavePayload::IntArray {
                    dimensions: layout.dimensions.clone(),
                    values: values.iter().map(Value::as_int).collect(),
                },
                ValueType::String => SavePayload::StringArray {
                    dimensions: layout.dimensions.clone(),
                    values: values.iter().map(Value::as_era_string).collect(),
                },
            };
        }
        let values = (0..length).map(|flat| {
            let mut indices = unflatten_index(&layout.dimensions, flat).unwrap_or_default();
            if let Some(character) = character {
                indices.insert(0, i64::from(character));
            }
            self.get(variable, &indices).clone()
        });
        match layout.value_type {
            ValueType::Integer => SavePayload::IntArray {
                dimensions: layout.dimensions.clone(),
                values: values.map(|value| value.as_int()).collect(),
            },
            ValueType::String => SavePayload::StringArray {
                dimensions: layout.dimensions.clone(),
                values: values.map(|value| value.as_era_string()).collect(),
            },
        }
    }

    fn lazy_dense_save_payload(
        &self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        length: usize,
    ) -> SavePayload {
        let default = self
            .data
            .variables
            .get(variable as usize)
            .filter(|value| match layout.value_type {
                ValueType::Integer => matches!(value, Value::Int(_)),
                ValueType::String => matches!(value, Value::Text(_)),
            })
            .cloned()
            .unwrap_or_else(|| default_value(layout));
        let entries = self
            .data
            .indexed_variables
            .variable(variable)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .filter_map(|(indices, value)| {
                let index = flatten_index(&layout.dimensions, indices)?;
                (index < length).then_some((index, value))
            });
        match layout.value_type {
            ValueType::Integer => {
                let mut values = vec![default.as_int(); length];
                for (index, value) in entries {
                    values[index] = value.as_int();
                }
                SavePayload::IntArray {
                    dimensions: layout.dimensions.clone(),
                    values,
                }
            }
            ValueType::String => {
                let mut values = vec![default.as_era_string(); length];
                for (index, value) in entries {
                    values[index] = value.as_era_string();
                }
                SavePayload::StringArray {
                    dimensions: layout.dimensions.clone(),
                    values,
                }
            }
        }
    }

    fn sparse_save_payload(
        &self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        length: usize,
    ) -> SavePayload {
        let default_ranges = self.sparse_default_ranges(variable, character, layout);
        let default = default_value(layout);
        match layout.value_type {
            ValueType::Integer => {
                let default = default.as_int();
                let mut values = self
                    .data
                    .indexed_variables
                    .variable(variable)
                    .into_iter()
                    .flat_map(|entries| entries.iter())
                    .filter_map(|(indices, value)| {
                        let element_indices = if let Some(character) = character {
                            (indices.first().copied() == Some(i64::from(character)))
                                .then_some(&indices[1..])?
                        } else {
                            indices.as_slice()
                        };
                        let index =
                            crate::store::flatten_index(&layout.dimensions, element_indices)?;
                        let baseline = self
                            .data
                            .sparse_defaults
                            .get(variable, layout.character, indices)
                            .map_or(default, Value::as_int);
                        (index < length && value.as_int() != baseline)
                            .then_some((index as u32, value.as_int()))
                    })
                    .collect::<Vec<_>>();
                values.sort_unstable_by_key(|(index, _)| *index);
                SavePayload::SparseIntArray {
                    dimensions: layout.dimensions.clone(),
                    default,
                    default_ranges: default_ranges
                        .iter()
                        .map(|(dimensions, value)| SparseIntDefaultRange {
                            dimensions: dimensions.clone(),
                            value: value.as_int(),
                        })
                        .collect(),
                    values,
                }
            }
            ValueType::String => {
                let default = default.as_era_string();
                let mut values = self
                    .data
                    .indexed_variables
                    .variable(variable)
                    .into_iter()
                    .flat_map(|entries| entries.iter())
                    .filter_map(|(indices, value)| {
                        let element_indices = if let Some(character) = character {
                            (indices.first().copied() == Some(i64::from(character)))
                                .then_some(&indices[1..])?
                        } else {
                            indices.as_slice()
                        };
                        let index =
                            crate::store::flatten_index(&layout.dimensions, element_indices)?;
                        let baseline = self
                            .data
                            .sparse_defaults
                            .get(variable, layout.character, indices)
                            .map(Value::as_era_string)
                            .unwrap_or_else(|| default.clone());
                        (index < length && value.as_era_string() != baseline)
                            .then_some((index as u32, value.as_era_string()))
                    })
                    .collect::<Vec<_>>();
                values.sort_unstable_by_key(|(index, _)| *index);
                SavePayload::SparseStringArray {
                    dimensions: layout.dimensions.clone(),
                    default,
                    default_ranges: default_ranges
                        .iter()
                        .map(|(dimensions, value)| SparseStringDefaultRange {
                            dimensions: dimensions.clone(),
                            value: value.as_era_string(),
                        })
                        .collect(),
                    values,
                }
            }
        }
    }

    pub(in crate::vm) fn sparse_default_ranges(
        &self,
        variable: VariableId,
        character: Option<u32>,
        layout: &brera_core::VariableLayout,
    ) -> Vec<(Vec<u32>, Value)> {
        let prefix = layout.character.then(|| character.map(i64::from)).flatten();
        self.data
            .sparse_defaults
            .scope(variable, prefix)
            .map(|(dimensions, value)| (dimensions.to_vec(), value.clone()))
            .collect()
    }

    pub(in crate::vm) fn reset_global_variables(&mut self) -> Result<(), VmEvent> {
        self.reset_global_variables_with_static(true)
    }

    pub(in crate::vm) fn reset_global_variables_for_load(&mut self) -> Result<(), ()> {
        self.reset_global_variables_with_static(false)
            .map_err(|_| ())
    }

    fn reset_global_variables_with_static(&mut self, reset_static: bool) -> Result<(), VmEvent> {
        let config = &self.program.extended_data;
        let maps = if reset_static {
            config
                .global_maps
                .iter()
                .chain(&config.static_maps)
                .cloned()
                .collect()
        } else {
            config.global_maps.clone()
        };
        let xmls = if reset_static {
            config
                .global_xmls
                .iter()
                .chain(&config.static_xmls)
                .cloned()
                .collect()
        } else {
            config.global_xmls.clone()
        };
        let data_tables = if reset_static {
            config
                .global_data_tables
                .iter()
                .chain(&config.static_data_tables)
                .cloned()
                .collect()
        } else {
            config.global_data_tables.clone()
        };
        if !self.can_retire_xml_documents(
            xmls.iter()
                .map(|name| brera_core::EraString::from(name.as_str())),
        ) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document archive exceeds the snapshot limit",
                Span::default(),
            ));
        }
        self.preflight_data_table_clears(&data_tables, Span::default())?;
        if reset_static {
            self.clear_array_find_cache();
            let mut sparse_targets = vec![false; self.program.variable_layouts.len()];
            let mut initializers = Vec::new();
            for (variable, layout) in self.program.variable_layouts.iter().enumerate() {
                if !global_layout(layout) {
                    continue;
                }
                let preserve_string_suffix = layout.value_type == ValueType::String
                    && !layout.dimensions.is_empty()
                    && !layout.initial_values.is_empty();
                if let Some(values) = self.data.dense_variables[variable].as_mut() {
                    if !preserve_string_suffix {
                        values.fill(default_value(layout));
                        if let Some(Some(dirty)) = self.data.dense_dirty.get_mut(variable) {
                            dirty.fill(false);
                        }
                        if let Some(Some(indices)) = self.data.dense_dirty_indices.get_mut(variable)
                        {
                            indices.clear();
                        }
                    }
                } else if !preserve_string_suffix {
                    self.data.variables[variable] = default_value(layout);
                    sparse_targets[variable] = true;
                }
                if !preserve_string_suffix {
                    self.data
                        .sparse_defaults
                        .remove_variable(variable as VariableId);
                }
                if !layout.initial_values.is_empty() {
                    initializers.push(variable as VariableId);
                }
            }
            retain_sparse_variables(&mut self.data.indexed_variables, &sparse_targets);
            for variable in initializers {
                self.initialize_variable(variable)?;
            }
        }
        self.reset_extended_data(maps, xmls, data_tables)
    }

    pub(in crate::vm) fn reset_data_variables(&mut self) -> Result<(), VmEvent> {
        let config = &self.program.extended_data;
        let maps = config.save_maps.clone();
        let xmls = config.save_xmls.clone();
        let data_tables = config.save_data_tables.clone();
        if !self.can_retire_xml_documents(
            xmls.iter()
                .map(|name| brera_core::EraString::from(name.as_str())),
        ) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document archive exceeds the snapshot limit",
                Span::default(),
            ));
        }
        self.preflight_data_table_clears(&data_tables, Span::default())?;
        self.clear_array_find_cache();
        let mut sparse_targets = vec![false; self.program.variable_layouts.len()];
        for (variable, layout) in self.program.variable_layouts.iter().enumerate() {
            if self
                .metadata
                .temporary_variables
                .contains(&(variable as VariableId))
            {
                continue;
            }
            if !Self::resets_data_layout(layout) {
                if layout.character {
                    sparse_targets[variable] = true;
                }
                continue;
            }
            let preserve_string_suffix = layout.value_type == ValueType::String
                && !layout.dimensions.is_empty()
                && !layout.initial_values.is_empty();
            if let Some(values) = self.data.dense_variables[variable].as_mut() {
                if !preserve_string_suffix {
                    values.fill(default_value(layout));
                    if let Some(Some(dirty)) = self.data.dense_dirty.get_mut(variable) {
                        dirty.fill(false);
                    }
                    if let Some(Some(indices)) = self.data.dense_dirty_indices.get_mut(variable) {
                        indices.clear();
                    }
                }
            } else if !preserve_string_suffix {
                self.data.variables[variable] = default_value(layout);
                sparse_targets[variable] = true;
            }
        }
        retain_sparse_variables(&mut self.data.indexed_variables, &sparse_targets);
        for variable in sparse_targets
            .iter()
            .enumerate()
            .filter_map(|(variable, remove)| remove.then_some(variable as VariableId))
        {
            self.data.sparse_defaults.remove_variable(variable);
        }
        self.data.character_count = 0;
        self.reset_extended_data(maps, xmls, data_tables)?;
        let declaration_initializers = self
            .program
            .variable_layouts
            .iter()
            .enumerate()
            .filter_map(|(variable, layout)| {
                (!layout.global
                    && !layout.constant
                    && !layout.reference
                    && !layout.character
                    && !layout.dynamic
                    && layout.computed == ComputedVariable::None
                    && !layout.initial_values.is_empty())
                .then_some(variable as VariableId)
            })
            .collect::<Vec<_>>();
        for variable in declaration_initializers {
            self.initialize_variable(variable)?;
        }
        for initial in self.program.initial_variables.clone() {
            if self
                .program
                .variable_layouts
                .get(initial.variable as usize)
                .is_some_and(|layout| !layout.global && !layout.character && !layout.dynamic)
            {
                let value = match self
                    .host_initial_values
                    .get(&initial.variable)
                    .cloned()
                    .unwrap_or(initial.value)
                {
                    InitialValue::Int(value) => Value::Int(value),
                    InitialValue::String(value) => Value::String(value),
                };
                self.set_internal(initial.variable, initial.indices, value);
            }
        }
        self.reset_runtime_defaults();
        Ok(())
    }

    pub(in crate::vm) fn resets_data_layout(layout: &brera_core::VariableLayout) -> bool {
        !layout.global
            && !layout.constant
            && !layout.reference
            && !layout.character
            && !layout.dynamic
            && layout.computed == ComputedVariable::None
    }

    pub(in crate::vm) fn reset_runtime_defaults(&mut self) {
        self.set_named_internal("ASSI", Value::Int(-1));
        self.set_named_internal("TARGET", Value::Int(1));
        self.set_named_indexed("EJAC", 0, Value::Int(10_000));
        self.set_named_internal("LASTLOAD_NO", Value::Int(-1));
        self.set_named_internal("LASTLOAD_VERSION", Value::Int(-1));
        self.set_named_internal("LASTLOAD_TEXT", Value::String(String::new()));
    }

    pub(in crate::vm) fn reset_extended_data(
        &mut self,
        maps: Vec<String>,
        xmls: Vec<String>,
        data_tables: Vec<String>,
    ) -> Result<(), VmEvent> {
        if !self.can_retire_xml_documents(
            xmls.iter()
                .map(|name| brera_core::EraString::from(name.as_str())),
        ) {
            return Err(self.fault(
                "E_XML_LIMIT",
                "XML document archive exceeds the snapshot limit",
                Span::default(),
            ));
        }
        self.map_allocation = None;
        self.xml_query_cache.clear();
        for name in maps {
            if let Some(map) = self
                .data
                .string_maps
                .get_mut(&brera_core::EraString::from(name.as_str()))
            {
                map.clear();
            }
        }
        for name in xmls {
            let name = brera_core::EraString::from(name.as_str());
            if !self.retire_xml_document(&name) {
                return Err(self.fault(
                    "E_XML_LIMIT",
                    "XML document archive exceeds the snapshot limit",
                    Span::default(),
                ));
            }
        }
        for name in data_tables {
            self.clear_data_table_rows(
                &brera_core::EraString::from(name.as_str()),
                None,
                Span::default(),
            )?;
        }
        self.data_table_query_cache.clear();
        Ok(())
    }

    pub(in crate::vm) fn reset_stain(&mut self, character: i64, span: Span) -> Result<(), VmEvent> {
        let character = self.validate_character(character, span)?;
        let Some(stain) = self.variable_ids.get("STAIN").copied() else {
            return Ok(());
        };
        let length = self
            .program
            .variable_layouts
            .get(stain as usize)
            .and_then(|layout| layout.dimensions.first())
            .copied()
            .unwrap_or(0);
        for index in 0..length {
            let value = self
                .program
                .project_config
                .stain_default
                .get(index as usize)
                .copied()
                .unwrap_or(0);
            self.set_internal(
                stain,
                vec![i64::from(character), i64::from(index)],
                Value::Int(value),
            );
        }
        Ok(())
    }

    fn load_save_entry_with_text_overlay(
        &mut self,
        entry: &SaveEntry,
        character: Option<u32>,
        legacy_text: bool,
    ) {
        self.load_entry_with_text_overlay(entry, character, None, legacy_text);
    }

    pub(in crate::vm) fn load_character_entry(
        &mut self,
        entry: &SaveEntry,
        character: u32,
        policy: &CharacterLoadPolicy,
    ) {
        self.load_entry(entry, Some(character), Some(policy));
    }

    fn load_entry(
        &mut self,
        entry: &SaveEntry,
        character: Option<u32>,
        character_policy: Option<&CharacterLoadPolicy>,
    ) {
        self.load_entry_with_text_overlay(entry, character, character_policy, false);
    }

    fn load_entry_with_text_overlay(
        &mut self,
        entry: &SaveEntry,
        character: Option<u32>,
        character_policy: Option<&CharacterLoadPolicy>,
        legacy_text: bool,
    ) {
        let key = self.program.project_config.variable_name_key(&entry.key);
        let Some(&variable) = self.variable_ids.get(&key) else {
            return;
        };
        let Some(layout) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .cloned()
        else {
            return;
        };
        if if let Some(policy) = character_policy {
            !self.character_file_entry_eligible(variable, &layout, policy)
        } else {
            !save_layout(&layout, character.is_some())
        } {
            return;
        }
        self.load_typed_entry_with_text_overlay(entry, variable, &layout, character, legacy_text);
    }

    #[cfg(test)]
    pub(in crate::vm) fn load_global_entry(&mut self, entry: &SaveEntry) -> Result<(), SaveError> {
        let mut tables =
            self.validate_extended_entries(std::slice::from_ref(entry), ExtendedSaveScope::Global)?;
        self.load_global_entry_with_text_overlay(entry, false, &mut tables)
    }

    pub(in crate::vm) fn load_global_entry_with_text_overlay(
        &mut self,
        entry: &SaveEntry,
        legacy_text: bool,
        tables: &mut HashMap<String, DataTable>,
    ) -> Result<(), SaveError> {
        if self.load_extended_entry(entry, ExtendedSaveScope::Global, tables)? {
            return Ok(());
        }
        let key = self.program.project_config.variable_name_key(&entry.key);
        let Some(&variable) = self.variable_ids.get(&key) else {
            return Ok(());
        };
        let Some(layout) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .cloned()
        else {
            return Ok(());
        };
        if !global_save_layout(&layout) {
            return Ok(());
        }
        self.load_typed_entry_with_text_overlay(entry, variable, &layout, None, legacy_text);
        Ok(())
    }

    pub(in crate::vm) fn validate_global_entries(
        &self,
        entries: &[SaveEntry],
    ) -> Result<(), SaveError> {
        self.validate_unique_save_keys(entries)?;
        self.validate_typed_entries(entries, false, true, None)
    }

    pub(in crate::vm) fn character_load_policy(
        &self,
        user_character_variables: &[String],
    ) -> CharacterLoadPolicy {
        CharacterLoadPolicy {
            user_variable_keys: user_character_variables
                .iter()
                .map(|name| self.program.project_config.variable_name_key(name))
                .collect(),
            has_user_metadata: !user_character_variables.is_empty(),
        }
    }

    pub(in crate::vm) fn validate_character_entries(
        &self,
        entries: &[SaveEntry],
        policy: &CharacterLoadPolicy,
    ) -> Result<(), SaveError> {
        self.validate_unique_save_keys(entries)?;
        self.validate_typed_entries(entries, true, false, Some(policy))
    }

    fn validate_unique_save_keys(&self, entries: &[SaveEntry]) -> Result<(), SaveError> {
        let mut keys = HashSet::with_capacity(entries.len());
        for entry in entries {
            let key = if is_extended_payload(&entry.value) {
                entry.key.clone()
            } else {
                self.program.project_config.variable_name_key(&entry.key)
            };
            if !keys.insert((key, save_payload_namespace(&entry.value))) {
                return Err(SaveError::InvalidEntry {
                    key: entry.key.clone(),
                    message: "save section contains a duplicate entry".into(),
                });
            }
        }
        Ok(())
    }

    fn validate_typed_entries(
        &self,
        entries: &[SaveEntry],
        character: bool,
        global: bool,
        character_file_policy: Option<&CharacterLoadPolicy>,
    ) -> Result<(), SaveError> {
        for entry in entries {
            if is_extended_payload(&entry.value) {
                continue;
            }
            let key = self.program.project_config.variable_name_key(&entry.key);
            let Some(&variable) = self.variable_ids.get(&key) else {
                continue;
            };
            let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
                continue;
            };
            let eligible = if let Some(policy) = character_file_policy {
                self.character_file_entry_eligible(variable, layout, policy)
            } else if character {
                save_layout(layout, true)
            } else if global {
                global_save_layout(layout)
            } else {
                save_layout(layout, false)
            };
            if !eligible {
                continue;
            }
            let valid = match (
                &entry.value,
                layout.value_type,
                layout.dimensions.is_empty(),
            ) {
                (SavePayload::Int(_), ValueType::Integer, true)
                | (SavePayload::String(_), ValueType::String, true) => true,
                (SavePayload::LegacyIntArray { dimensions, rows }, ValueType::Integer, false) => {
                    dimensions.len() == layout.dimensions.len()
                        && crate::valid_legacy_int_rows(dimensions, rows)
                }
                (SavePayload::IntArray { dimensions, values }, ValueType::Integer, false) => {
                    valid_save_array(dimensions, values.len(), layout.dimensions.len())
                }
                (SavePayload::StringArray { dimensions, values }, ValueType::String, false) => {
                    valid_save_array(dimensions, values.len(), layout.dimensions.len())
                }
                (
                    SavePayload::SparseIntArray {
                        dimensions,
                        default_ranges,
                        values,
                        ..
                    },
                    ValueType::Integer,
                    false,
                ) => {
                    valid_sparse_save_array(dimensions, values, layout.dimensions.len(), |_| false)
                        && default_ranges.len() <= 1_000_000
                        && crate::save_array_length(dimensions)
                            .and_then(|length| length.checked_mul(default_ranges.len()))
                            .is_some_and(|work| work <= crate::MAX_SAVE_DEFAULT_RANGE_WORK)
                        && default_ranges.iter().all(|range| {
                            valid_default_range_dimensions(&range.dimensions, dimensions)
                        })
                }
                (
                    SavePayload::SparseStringArray {
                        dimensions,
                        default_ranges,
                        values,
                        ..
                    },
                    ValueType::String,
                    false,
                ) => {
                    valid_sparse_save_array(dimensions, values, layout.dimensions.len(), |_| false)
                        && default_ranges.len() <= 1_000_000
                        && crate::save_array_length(dimensions)
                            .and_then(|length| length.checked_mul(default_ranges.len()))
                            .is_some_and(|work| work <= crate::MAX_SAVE_DEFAULT_RANGE_WORK)
                        && default_ranges.iter().all(|range| {
                            valid_default_range_dimensions(&range.dimensions, dimensions)
                        })
                }
                _ => false,
            };
            if !valid {
                return Err(SaveError::InvalidEntry {
                    key: entry.key.clone(),
                    message: "payload does not match the variable layout".into(),
                });
            }
        }
        Ok(())
    }

    fn character_file_entry_eligible(
        &self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        policy: &CharacterLoadPolicy,
    ) -> bool {
        let Some(name) = self.program.variables.get(variable as usize) else {
            return false;
        };
        let key = self.program.project_config.variable_name_key(name);
        if brera_core::variable_exact(&key).is_some() {
            !policy.user_variable_keys.contains(&key) && character_transfer_layout(layout)
        } else {
            save_layout(layout, true)
                && (!policy.has_user_metadata || policy.user_variable_keys.contains(&key))
        }
    }

    fn is_save_description_key(&self, name: &str) -> bool {
        self.program.project_config.variable_name_key(name) == "SAVEDATA_TEXT"
    }

    pub(in crate::vm) fn load_extended_entry(
        &mut self,
        entry: &SaveEntry,
        scope: ExtendedSaveScope,
        tables: &mut HashMap<String, DataTable>,
    ) -> Result<bool, SaveError> {
        let config = &self.program.extended_data;
        let allowed = |save: &[String], global: &[String]| match scope {
            ExtendedSaveScope::Slot => save.contains(&entry.key),
            ExtendedSaveScope::Global => global.contains(&entry.key),
        };
        let map = allowed(&config.save_maps, &config.global_maps);
        let xml_registered = allowed(&config.save_xmls, &config.global_xmls);
        let data_table = allowed(&config.save_data_tables, &config.global_data_tables);
        match &entry.value {
            SavePayload::Map(values) if map => {
                self.validate_map_keys(entry, values)?;
                let name = brera_core::EraString::from(entry.key.as_str());
                let replacement: StringMap = values.iter().cloned().collect();
                let (referenced_maps, _) = self.receiver_generation_references();
                let preserve_old = self
                    .data
                    .string_map_generations
                    .get(&name)
                    .is_some_and(|generation| referenced_maps.contains(generation));
                let Some((entries, bytes)) =
                    super::persistence::map_snapshot_budget_after_replace_with_retired(
                        &self.data.string_maps,
                        &self.data.retired_string_maps,
                        &name,
                        &replacement,
                        preserve_old,
                    )
                else {
                    return Err(extended_data_limit(&entry.key));
                };
                let current_exists = self.data.string_maps.contains_key(&name);
                if entries > MAX_SNAPSHOT_MAP_ENTRIES
                    || bytes > MAX_SNAPSHOT_MAP_BYTES
                    || self.data.string_maps.len()
                        + self.data.retired_string_maps.len()
                        + usize::from(!current_exists)
                        + usize::from(preserve_old && current_exists)
                        > MAX_SNAPSHOT_STRING_MAPS
                {
                    return Err(extended_data_limit(&entry.key));
                }
                self.replace_map_generation(&name);
                self.data.string_maps.insert(name.clone(), replacement);
                Ok(true)
            }
            SavePayload::Xml(xml) if xml_registered => {
                let normalized =
                    XmlArena::normalize_saved(xml).map_err(|error| SaveError::ExtendedData {
                        key: entry.key.clone(),
                        message: error.to_string(),
                    })?;
                let name = brera_core::EraString::from(entry.key.as_str());
                let count = self.data.xml_documents.len()
                    + usize::from(!self.data.xml_documents.contains_key(&name));
                let bytes =
                    xml_snapshot_bytes_after_replace(&self.data.xml_documents, &name, &normalized)
                        .ok_or_else(|| extended_data_limit(&entry.key))?;
                if count > MAX_SNAPSHOT_XML_DOCUMENTS || bytes > MAX_SNAPSHOT_XML_BYTES {
                    return Err(extended_data_limit(&entry.key));
                }
                self.replace_xml_document(name, normalized);
                Ok(true)
            }
            SavePayload::DataTable { .. } if data_table => {
                let table = tables
                    .remove(&entry.key)
                    .ok_or_else(|| SaveError::ExtendedData {
                        key: entry.key.clone(),
                        message: "validated DataTable is unavailable".into(),
                    })?;
                let name = brera_core::EraString::from(entry.key.as_str());
                let (_, referenced_tables) = self.receiver_generation_references();
                let preserve_old = self
                    .data
                    .data_table_generations
                    .get(&name)
                    .is_some_and(|generation| referenced_tables.contains(generation));
                let Some((count, rows, cells, bytes)) =
                    super::persistence::data_table_snapshot_budget_after_replace_with_retired(
                        &self.data.data_tables,
                        &self.data.retired_data_tables,
                        &name,
                        &table,
                        preserve_old,
                    )
                else {
                    return Err(extended_data_limit(&entry.key));
                };
                let (captured_rows, captured_cells, captured_bytes) =
                    super::persistence::data_table_capture_budget(&self.data_table_row_captures)
                        .ok_or_else(|| extended_data_limit(&entry.key))?;
                if count > MAX_SNAPSHOT_TABLES
                    || rows
                        .checked_add(captured_rows)
                        .is_none_or(|rows| rows > MAX_SNAPSHOT_TABLE_ROWS)
                    || cells
                        .checked_add(captured_cells)
                        .is_none_or(|cells| cells > MAX_SNAPSHOT_TABLE_CELLS)
                    || bytes
                        .checked_add(captured_bytes)
                        .is_none_or(|bytes| bytes > MAX_SNAPSHOT_TABLE_BYTES)
                {
                    return Err(extended_data_limit(&entry.key));
                }
                self.replace_data_table(name, table);
                Ok(true)
            }
            SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. }
                if map || xml_registered || data_table =>
            {
                Err(SaveError::ExtendedData {
                    key: entry.key.clone(),
                    message: "payload does not match registered extended data".into(),
                })
            }
            SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. } => Ok(true),
            _ => Ok(false),
        }
    }

    pub(in crate::vm) fn validate_extended_entries(
        &self,
        entries: &[SaveEntry],
        scope: ExtendedSaveScope,
    ) -> Result<HashMap<String, DataTable>, SaveError> {
        let config = &self.program.extended_data;
        let allowed = |key: &str, save: &[String], global: &[String]| match scope {
            ExtendedSaveScope::Slot => save.iter().any(|name| name == key),
            ExtendedSaveScope::Global => global.iter().any(|name| name == key),
        };
        let mut tables = HashMap::new();
        let mut rows = 0_usize;
        let mut cells = 0_usize;
        let mut bytes = 0_usize;
        for entry in entries {
            let map = allowed(&entry.key, &config.save_maps, &config.global_maps);
            let xml_registered = allowed(&entry.key, &config.save_xmls, &config.global_xmls);
            let data_table = allowed(
                &entry.key,
                &config.save_data_tables,
                &config.global_data_tables,
            );
            match &entry.value {
                SavePayload::Map(values) if map => self.validate_map_keys(entry, values)?,
                SavePayload::Xml(xml) if xml_registered => {
                    validate_document_allow_empty(xml).map_err(|error| {
                        SaveError::ExtendedData {
                            key: entry.key.clone(),
                            message: error.to_string(),
                        }
                    })?;
                }
                SavePayload::DataTable { schema, data } if data_table => {
                    if let Some(previous) = tables.remove(&entry.key) {
                        let (old_rows, old_cells, old_bytes) =
                            prepared_table_budget(&entry.key, &previous)
                                .ok_or_else(|| extended_data_limit(&entry.key))?;
                        rows -= old_rows;
                        cells -= old_cells;
                        bytes -= old_bytes;
                    }
                    let table = crate::data_table_xml::from_save_xml(&entry.key, schema, data)
                        .map_err(|error| SaveError::ExtendedData {
                            key: entry.key.clone(),
                            message: error.to_string(),
                        })?;
                    let (added_rows, added_cells, added_bytes) =
                        prepared_table_budget(&entry.key, &table)
                            .ok_or_else(|| extended_data_limit(&entry.key))?;
                    rows = rows
                        .checked_add(added_rows)
                        .ok_or_else(|| extended_data_limit(&entry.key))?;
                    cells = cells
                        .checked_add(added_cells)
                        .ok_or_else(|| extended_data_limit(&entry.key))?;
                    bytes = bytes
                        .checked_add(added_bytes)
                        .ok_or_else(|| extended_data_limit(&entry.key))?;
                    if tables.len() >= MAX_SNAPSHOT_TABLES
                        || rows > MAX_SNAPSHOT_TABLE_ROWS
                        || cells > MAX_SNAPSHOT_TABLE_CELLS
                        || bytes > MAX_SNAPSHOT_TABLE_BYTES
                    {
                        return Err(extended_data_limit(&entry.key));
                    }
                    tables.insert(entry.key.clone(), table);
                }
                SavePayload::Map(_) | SavePayload::Xml(_) | SavePayload::DataTable { .. }
                    if map || xml_registered || data_table =>
                {
                    return Err(SaveError::ExtendedData {
                        key: entry.key.clone(),
                        message: "payload does not match registered extended data".into(),
                    });
                }
                _ => {}
            }
        }
        Ok(tables)
    }

    fn validate_map_keys(
        &self,
        entry: &SaveEntry,
        values: &[(brera_core::EraString, brera_core::EraString)],
    ) -> Result<(), SaveError> {
        let mut keys = HashSet::with_capacity(values.len());
        for (key, _) in values {
            if !keys.insert(key.to_utf16()) {
                return Err(SaveError::ExtendedData {
                    key: entry.key.clone(),
                    message: "map contains duplicate keys".into(),
                });
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::vm) fn load_typed_entry(
        &mut self,
        entry: &SaveEntry,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
    ) {
        self.load_typed_entry_with_text_overlay(entry, variable, layout, character, false);
    }

    fn load_typed_entry_with_text_overlay(
        &mut self,
        entry: &SaveEntry,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        legacy_text: bool,
    ) {
        match (
            &entry.value,
            layout.value_type,
            layout.dimensions.is_empty(),
        ) {
            (SavePayload::Int(value), ValueType::Integer, true) => {
                let indices = character.map_or_else(Vec::new, |value| vec![i64::from(value)]);
                self.set_internal(variable, indices, Value::Int(*value));
            }
            (SavePayload::String(value), ValueType::String, true) => {
                let indices = character.map_or_else(Vec::new, |value| vec![i64::from(value)]);
                self.set_internal(variable, indices, Value::String(value.clone()));
            }
            (SavePayload::LegacyIntArray { rows, .. }, ValueType::Integer, false) => {
                for row in rows {
                    if row
                        .coordinates
                        .iter()
                        .zip(&layout.dimensions)
                        .any(|(index, bound)| index >= bound)
                    {
                        continue;
                    }
                    for (column, value) in row
                        .values
                        .iter()
                        .enumerate()
                        .take(*layout.dimensions.last().unwrap() as usize)
                    {
                        let mut indices =
                            character.map_or_else(Vec::new, |value| vec![i64::from(value)]);
                        indices.extend(row.coordinates.iter().map(|index| i64::from(*index)));
                        indices.push(column as i64);
                        self.set_internal(variable, indices, Value::Int(*value));
                    }
                }
            }
            (SavePayload::IntArray { dimensions, values }, ValueType::Integer, false) => {
                let source = values.iter().copied().map(Value::Int).collect();
                if legacy_text && dimensions.len() == 1 {
                    self.load_legacy_text_save_array(
                        variable, layout, character, dimensions, source,
                    )
                } else {
                    self.load_save_array(variable, layout, character, dimensions, source)
                }
            }
            (SavePayload::StringArray { dimensions, values }, ValueType::String, false) => {
                let source = values.iter().cloned().map(Value::String).collect();
                if legacy_text && dimensions.len() == 1 {
                    self.load_legacy_text_save_array(
                        variable, layout, character, dimensions, source,
                    )
                } else {
                    self.load_save_array(variable, layout, character, dimensions, source)
                }
            }
            (
                SavePayload::SparseIntArray {
                    dimensions,
                    default,
                    default_ranges,
                    values,
                    ..
                },
                ValueType::Integer,
                false,
            ) => {
                let ranges = default_ranges
                    .iter()
                    .map(|range| (range.dimensions.clone(), Value::Int(range.value)))
                    .collect();
                let source = values
                    .iter()
                    .map(|(index, value)| (*index, Value::Int(*value)));
                if legacy_text && dimensions.len() == 1 {
                    self.load_legacy_text_sparse_save_array(
                        variable,
                        layout,
                        character,
                        dimensions,
                        Value::Int(*default),
                        ranges,
                        source,
                    );
                } else {
                    self.load_sparse_save_array(
                        variable,
                        layout,
                        character,
                        dimensions,
                        Value::Int(*default),
                        ranges,
                        source,
                    );
                }
            }
            (
                SavePayload::SparseStringArray {
                    dimensions,
                    default,
                    default_ranges,
                    values,
                    ..
                },
                ValueType::String,
                false,
            ) => {
                let ranges = default_ranges
                    .iter()
                    .map(|range| (range.dimensions.clone(), Value::String(range.value.clone())))
                    .collect();
                let source = values
                    .iter()
                    .map(|(index, value)| (*index, Value::String(value.clone())));
                if legacy_text && dimensions.len() == 1 {
                    self.load_legacy_text_sparse_save_array(
                        variable,
                        layout,
                        character,
                        dimensions,
                        Value::String(default.clone()),
                        ranges,
                        source,
                    );
                } else {
                    self.load_sparse_save_array(
                        variable,
                        layout,
                        character,
                        dimensions,
                        Value::String(default.clone()),
                        ranges,
                        source,
                    );
                }
            }
            _ => {}
        }
    }

    pub(in crate::vm) fn load_save_array(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        source_dimensions: &[u32],
        source: Vec<Value>,
    ) {
        let Some(length) = crate::save_array_length(&layout.dimensions) else {
            return;
        };
        // Binary saves expand a uniform fill into individual elements.
        if length >= SPARSE_FIRST_LENGTH
            && source_dimensions == layout.dimensions
            && source.len() == length
            && let Some(fill) = source.last()
            && *fill != default_value(layout)
            && source[length / 2..].iter().all(|value| value == fill)
            && self.fill_sparse_array(variable, layout, fill)
        {
            for (index, value) in source.iter().enumerate() {
                if value != fill {
                    self.set_internal(variable, vec![index as i64], value.clone());
                }
            }
            return;
        }
        if length > 2_000_000 {
            self.clear_array_storage(variable, layout, character);
            for (flat, value) in source.into_iter().enumerate() {
                if value == default_value(layout) {
                    continue;
                }
                let Some(mut indices) = unflatten_index(source_dimensions, flat) else {
                    continue;
                };
                let Some(destination_flat) =
                    crate::store::flatten_index(&layout.dimensions, &indices)
                else {
                    continue;
                };
                indices = unflatten_index(&layout.dimensions, destination_flat).unwrap_or_default();
                if let Some(character) = character {
                    indices.insert(0, i64::from(character));
                }
                self.set_internal(variable, indices, value);
            }
            return;
        }
        let mut destination = vec![default_value(layout); length];
        if !copy_array_intersection(
            &source,
            source_dimensions,
            &mut destination,
            &layout.dimensions,
        ) {
            return;
        }
        if character.is_none()
            && !layout.character
            && !layout.reference
            && !layout.dynamic
            && !self.data.reference_bindings.contains_key(&variable)
            && !self.data.reference_storage_bindings.contains_key(&variable)
            && self.data.frame_dense_lengths.get(variable as usize) == Some(&Some(length))
        {
            let default = default_value(layout);
            let nondefault = destination
                .iter()
                .enumerate()
                .filter_map(|(index, value)| (value != &default).then_some(index))
                .collect::<Vec<_>>();
            if nondefault.is_empty() {
                self.clear_array_storage(variable, layout, None);
                return;
            }
            if length < SPARSE_FIRST_LENGTH
                || nondefault.len() >= SPARSE_FIRST_NONDEFAULT_LIMIT
                || self.data.dense_variables[variable as usize].is_some()
            {
                self.clear_array_storage(variable, layout, None);
                let mut dirty = vec![false; length];
                for &index in &nondefault {
                    dirty[index] = true;
                }
                self.data.dense_variables[variable as usize] = Some(destination);
                self.data.dense_dirty[variable as usize] = Some(dirty);
                self.data.dense_dirty_indices[variable as usize] = Some(nondefault);
                return;
            }
        }
        for (flat, value) in destination.into_iter().enumerate() {
            let mut indices = unflatten_index(&layout.dimensions, flat).unwrap_or_default();
            if let Some(character) = character {
                indices.insert(0, i64::from(character));
            }
            self.set_internal(variable, indices, value);
        }
    }

    fn load_legacy_text_save_array(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        source_dimensions: &[u32],
        source: Vec<Value>,
    ) {
        for (flat, value) in source.into_iter().enumerate() {
            let Some(mut indices) = unflatten_index(source_dimensions, flat) else {
                continue;
            };
            let Some(destination_flat) = crate::store::flatten_index(&layout.dimensions, &indices)
            else {
                continue;
            };
            indices = unflatten_index(&layout.dimensions, destination_flat).unwrap_or_default();
            if let Some(character) = character {
                indices.insert(0, i64::from(character));
            }
            self.set_internal(variable, indices, value);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load_legacy_text_sparse_save_array(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        source_dimensions: &[u32],
        default: Value,
        ranges: Vec<(Vec<u32>, Value)>,
        source: impl IntoIterator<Item = (u32, Value)>,
    ) {
        let Some(extent) = source_dimensions
            .first()
            .zip(layout.dimensions.first())
            .map(|(source, destination)| (*source).min(*destination))
            .filter(|extent| *extent > 0)
        else {
            return;
        };
        let prefix = if layout.character {
            character.map(|value| vec![i64::from(value)])
        } else {
            Some(Vec::new())
        };
        let Some(prefix) = prefix else { return };
        self.invalidate_array_find_cache(variable);
        if self.data.dense_variables[variable as usize].is_some() {
            for index in 0..extent {
                let value = ranges
                    .iter()
                    .rev()
                    .find(|(dimensions, _)| dimensions[0] > index)
                    .map_or(&default, |(_, value)| value)
                    .clone();
                self.set_internal(variable, vec![i64::from(index)], value);
            }
        } else {
            self.data
                .indexed_variables
                .remove_region(variable, &prefix, &[extent]);
            self.data
                .sparse_defaults
                .insert(variable, prefix.clone(), vec![extent], default);
            for (dimensions, value) in ranges {
                let extent = dimensions[0].min(extent);
                if extent > 0 {
                    self.data
                        .sparse_defaults
                        .insert(variable, prefix.clone(), vec![extent], value);
                }
            }
        }
        for (flat, value) in source {
            if flat >= extent {
                continue;
            }
            let Some(mut indices) = unflatten_index(source_dimensions, flat as usize) else {
                continue;
            };
            if let Some(character) = character {
                indices.insert(0, i64::from(character));
            }
            self.set_internal(variable, indices, value);
        }
    }

    pub(in crate::vm) fn clear_array_storage(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
    ) {
        self.invalidate_array_find_cache(variable);
        self.data
            .sparse_defaults
            .remove_scope(variable, character.map(i64::from));
        if let Some(character) = character {
            self.data.indexed_variables.index_characters(variable);
            self.data
                .indexed_variables
                .remove_character(variable, i64::from(character));
        } else {
            self.data.indexed_variables.remove_variable(variable);
            self.data.sparse_variable_ids.remove(&variable);
            self.data.dense_variables[variable as usize] = None;
            self.data.dense_dirty[variable as usize] = None;
            self.data.dense_dirty_indices[variable as usize] = None;
            self.data.variables[variable as usize] = default_value(layout);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load_sparse_save_array(
        &mut self,
        variable: VariableId,
        layout: &brera_core::VariableLayout,
        character: Option<u32>,
        source_dimensions: &[u32],
        default: Value,
        ranges: Vec<(Vec<u32>, Value)>,
        source: impl IntoIterator<Item = (u32, Value)>,
    ) {
        let Some(source_length) = crate::save_array_length(source_dimensions) else {
            return;
        };
        let destination_length = crate::save_array_length(&layout.dimensions).unwrap_or(0);
        let prefix = if layout.character {
            character.map(|value| vec![i64::from(value)])
        } else {
            Some(Vec::new())
        };
        let Some(prefix) = prefix else { return };
        self.clear_array_storage(variable, layout, character);
        let intersect = |dimensions: &[u32]| {
            (dimensions.len() == layout.dimensions.len())
                .then(|| {
                    dimensions
                        .iter()
                        .zip(&layout.dimensions)
                        .map(|(source, destination)| (*source).min(*destination))
                        .collect::<Vec<_>>()
                })
                .filter(|dimensions| dimensions.iter().all(|extent| *extent > 0))
        };
        if default != default_value(layout)
            && let Some(dimensions) = intersect(source_dimensions)
        {
            self.data
                .sparse_defaults
                .insert(variable, prefix.clone(), dimensions, default);
        }
        for (dimensions, value) in ranges {
            if let Some(dimensions) = intersect(&dimensions) {
                self.data
                    .sparse_defaults
                    .insert(variable, prefix.clone(), dimensions, value);
            }
        }
        for (flat, value) in source {
            let flat = usize::try_from(flat).unwrap_or(usize::MAX);
            if flat >= source_length {
                continue;
            }
            let Some(mut indices) = unflatten_index(source_dimensions, flat) else {
                continue;
            };
            let Some(destination_flat) = crate::store::flatten_index(&layout.dimensions, &indices)
                .filter(|index| *index < destination_length)
            else {
                continue;
            };
            indices = unflatten_index(&layout.dimensions, destination_flat).unwrap_or_default();
            if let Some(character) = character {
                indices.insert(0, i64::from(character));
            }
            self.set_internal(variable, indices, value);
        }
    }

    pub(in crate::vm) fn integer_variable(&self, name: &str) -> i64 {
        self.variable_ids
            .get(name)
            .map_or(0, |variable| self.get(*variable, &[]).as_int())
    }

    pub(in crate::vm) fn string_variable(&self, name: &str) -> String {
        self.variable_ids
            .get(name)
            .map_or_else(String::new, |variable| self.get(*variable, &[]).as_string())
    }

    pub(in crate::vm) fn set_named_internal(&mut self, name: &str, value: Value) {
        if let Some(variable) = self.variable_ids.get(name).copied() {
            self.set_internal(variable, Vec::new(), value);
        }
    }

    pub(in crate::vm) fn set_named_indexed(&mut self, name: &str, index: i64, value: Value) {
        if let Some(variable) = self.variable_ids.get(name).copied() {
            self.set_internal(variable, vec![index], value);
        }
    }

    pub(in crate::vm) fn write_string_results(
        &mut self,
        values: &[String],
        output: Option<VariableId>,
        span: Span,
    ) -> Result<usize, RuntimeFault> {
        let (variable, capacity) = self.string_results_target(output, span)?;
        let written = values.len().min(capacity);
        for (index, value) in values.iter().take(written).enumerate() {
            self.set_internal(variable, vec![index as i64], Value::String(value.clone()));
        }
        Ok(written)
    }

    pub(in crate::vm) fn write_era_string_results(
        &mut self,
        values: &[brera_core::EraString],
        output: Option<VariableId>,
        span: Span,
    ) -> Result<usize, RuntimeFault> {
        let (variable, capacity) = self.string_results_target(output, span)?;
        let written = values.len().min(capacity);
        for (index, value) in values.iter().take(written).enumerate() {
            self.set_internal(variable, vec![index as i64], Value::String(value.clone()));
        }
        Ok(written)
    }
}

fn prepared_table_budget(name: &str, table: &DataTable) -> Option<(usize, usize, usize)> {
    let rows = table.rows.len();
    let cells = rows.checked_mul(table.columns.len())?;
    let bytes = name
        .encode_utf16()
        .count()
        .checked_mul(2)?
        .checked_add(table.allocation_bytes()?)?;
    Some((rows, cells, bytes))
}

fn extended_data_limit(key: &str) -> SaveError {
    SaveError::ExtendedData {
        key: key.into(),
        message: "extended data exceeds the runtime snapshot limit".into(),
    }
}

fn save_payload_namespace(payload: &SavePayload) -> u8 {
    match payload {
        SavePayload::Map(_) => 1,
        SavePayload::Xml(_) => 2,
        SavePayload::DataTable { .. } => 3,
        _ => 0,
    }
}

fn is_extended_payload(payload: &SavePayload) -> bool {
    save_payload_namespace(payload) != 0
}

fn valid_sparse_save_array<T>(
    dimensions: &[u32],
    values: &[(u32, T)],
    expected_rank: usize,
    _is_default: impl Fn(&T) -> bool,
) -> bool {
    let Some(length) = crate::save_array_length(dimensions) else {
        return false;
    };
    if dimensions.len() != expected_rank || values.len() > crate::MAX_SAVE_ARRAY_STORED_VALUES {
        return false;
    }
    let mut previous = None;
    values.iter().all(|(index, _value)| {
        let index = *index as usize;
        let valid = index < length && previous.is_none_or(|previous| index > previous);
        if valid {
            previous = Some(index);
        }
        valid
    })
}

fn valid_default_range_dimensions(range: &[u32], dimensions: &[u32]) -> bool {
    range.len() == dimensions.len()
        && range
            .iter()
            .zip(dimensions)
            .all(|(saved, current)| *saved > 0 && *saved <= *current)
}
