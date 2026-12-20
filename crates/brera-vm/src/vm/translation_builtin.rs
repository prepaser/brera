use super::*;

impl Vm {
    fn translation_lookup<'a>(&'a self, table: &str, key: &str) -> Option<&'a str> {
        let translations = &self.program.translations;
        let table = if translations.param_names && table == "Palam" {
            "Param"
        } else {
            table
        };
        let rows = translations.tables.get(table)?;
        if let Some(indices) = self.metadata.translation_indices.get(table) {
            let pos = indices.partition_point(|&index| rows[index].0.as_str() < key);
            let row = &rows[*indices.get(pos)?];
            return (row.0 == key).then_some(row.1.as_str());
        }
        rows.iter()
            .find_map(|(original, value)| (original == key).then_some(value.as_str()))
    }
    pub(super) fn translate_name(
        &mut self,
        table: &Value,
        key: &Value,
        span: Span,
    ) -> Result<Value, VmEvent> {
        let Value::Text(name) = table else {
            return Err(self.fault(
                "E_TR_NAME_TABLE",
                "TR_NAME requires a table name or variable",
                span,
            ));
        };
        let (table, spec) = brera_core::project_name_table_alias(&name.to_string_lossy())
            .ok_or_else(|| self.fault("E_TR_NAME_TABLE", "TR_NAME table does not exist", span))?;
        let target = spec
            .targets
            .first()
            .expect("registered translation table target");
        let variable = self.resolve_variable(target.variable);
        let dimension = target.dimension
            + u32::from(
                variable.is_some_and(|id| self.program.variable_layouts[id as usize].character),
            );
        let name_variable = spec
            .name_variable
            .and_then(|name| self.resolve_variable(name));
        let name_array_populated = self.translation_names_populated(name_variable);
        let original = match key {
            Value::Text(key) => {
                if key.is_empty() {
                    None
                } else if self.translation_name_exists(name_variable, key) {
                    Some(key.clone())
                } else if !name_array_populated {
                    key.as_str().and_then(|key| {
                        self.program
                            .index_names
                            .iter()
                            .find(|entry| {
                                Some(entry.variable) == variable
                                    && entry.dimension == dimension
                                    && entry.name == key
                            })
                            .map(|entry| entry.name.clone().into())
                    })
                } else {
                    None
                }
            }
            Value::Int(index) => self
                .translation_name_at_index(name_variable, *index)
                .or_else(|| {
                    if !name_array_populated {
                        self.program
                            .index_names
                            .iter()
                            .find(|entry| {
                                Some(entry.variable) == variable
                                    && entry.dimension == dimension
                                    && entry.index == *index
                                    && !entry.name.is_empty()
                            })
                            .map(|entry| entry.name.clone().into())
                    } else {
                        None
                    }
                }),
            Value::Empty => None,
        };
        let Some(original) = original else {
            return Err(self.fault(
                "E_TR_NAME_KEY",
                "TR_NAME source name or index does not exist",
                span,
            ));
        };
        Ok(self.translate_read(Value::string(original), table, true))
    }

    fn translation_names_populated(&self, variable: Option<VariableId>) -> bool {
        let Some(variable) = variable else {
            return false;
        };
        let Some(length) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .and_then(|layout| layout.dimensions.first())
        else {
            return false;
        };
        (0..*length as i64).any(|index| !self.get(variable, &[index]).as_string().is_empty())
    }

    fn translation_name_exists(
        &self,
        variable: Option<VariableId>,
        name: &brera_core::EraString,
    ) -> bool {
        if name.is_empty() {
            return false;
        }
        let Some(variable) = variable else {
            return false;
        };
        let Some(length) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .and_then(|layout| layout.dimensions.first())
        else {
            return false;
        };
        (0..*length as i64).any(|index| self.get(variable, &[index]).as_era_string() == *name)
    }

    fn translation_name_at_index(
        &self,
        variable: Option<VariableId>,
        index: i64,
    ) -> Option<brera_core::EraString> {
        let variable = variable?;
        let layout = self.program.variable_layouts.get(variable as usize)?;
        let length = *layout.dimensions.first()? as i64;
        if !(0..length).contains(&index) {
            return None;
        }
        let name = self.get(variable, &[index]).as_era_string();
        if name.is_empty()
            || (0..index).any(|earlier| self.get(variable, &[earlier]).as_era_string() == name)
        {
            None
        } else {
            Some(name)
        }
    }

    pub(super) fn translation_table_for_variable(
        &self,
        variable: VariableId,
    ) -> Option<brera_core::TranslationTable> {
        if !self.program.translations.has_name_tables() {
            return None;
        }
        let name = self.program.variables.get(variable as usize)?;
        brera_core::project_name_table_alias(name).map(|(table, _)| table)
    }

    pub(super) fn translate_read(
        &mut self,
        value: Value,
        table: brera_core::TranslationTable,
        try_translate: bool,
    ) -> Value {
        let Value::Text(text) = value else {
            return value;
        };
        let Some(original) = text.as_str() else {
            return Value::Text(text);
        };
        let table = self.effective_translation_table(table);
        let Some(translated) = self
            .translation_lookup(table.name(), original)
            .map(str::to_owned)
        else {
            return Value::Text(text);
        };
        if try_translate {
            self.set_translation_last_ret(&translated);
            Value::string(translated)
        } else {
            self.remember_translation(original, table);
            Value::Text(text)
        }
    }

    pub(super) fn translate_all_for_form(
        &mut self,
        value: Value,
        exact: bool,
        fallback: bool,
    ) -> Value {
        let original = value.as_era_string();
        let Some(original_text) = original.as_str() else {
            if fallback && let Some(translated) = self.translate_all_fallback_era(&original) {
                return Value::Text(translated);
            }
            return Value::Text(original);
        };
        let mut translated = original_text.to_owned();
        let mut exact_found = false;
        if exact
            && let Some(value) = self
                .translation_lookup("ALL", original_text)
                .map(str::to_owned)
        {
            self.set_translation_last_ret(&value);
            translated = value;
            exact_found = true;
        }
        if fallback && !exact_found {
            translated = self
                .translate_all_fallback(original_text)
                .unwrap_or_else(|| original_text.to_owned());
        }
        Value::string(translated)
    }

    fn translate_all_fallback_era(
        &self,
        original: &brera_core::EraString,
    ) -> Option<brera_core::EraString> {
        let units = original.to_utf16();
        if original.is_empty()
            || self
                .data
                .translation_memory
                .last_ret
                .as_ref()
                .is_some_and(|value| !value.is_empty() && utf16_contains(&units, value))
        {
            return None;
        }
        for item in self.data.translation_memory.recent.iter().rev() {
            if let Some(translated) = self.translation_lookup(item.table.name(), &item.original)
                && let Some(value) = utf16_replace(&units, &item.original, translated)
            {
                return Some(value);
            }
        }
        None
    }

    fn effective_translation_table(
        &self,
        table: brera_core::TranslationTable,
    ) -> brera_core::TranslationTable {
        if table == brera_core::TranslationTable::Palam && self.program.translations.param_names {
            brera_core::TranslationTable::Param
        } else {
            table
        }
    }

    fn set_translation_last_ret(&mut self, value: &str) {
        self.data.translation_memory.last_ret =
            (value.len() <= MAX_TRANSLATION_ENTRY_BYTES).then(|| value.to_owned());
        self.trim_translation_memory();
    }

    fn remember_translation(&mut self, original: &str, table: brera_core::TranslationTable) {
        if original.is_empty() || original.len() > MAX_TRANSLATION_ENTRY_BYTES {
            return;
        }
        if self
            .data
            .translation_memory
            .recent
            .iter()
            .any(|entry| entry.original == original && entry.table == table)
        {
            return;
        }
        while self.data.translation_memory.recent.len() >= MAX_TRANSLATION_HISTORY {
            self.data.translation_memory.recent.remove(0);
        }
        self.data.translation_memory.recent.push(RecentTranslation {
            original: original.to_owned(),
            table,
        });
        self.trim_translation_memory();
    }

    fn trim_translation_memory(&mut self) {
        while !self.data.translation_memory.is_valid()
            && !self.data.translation_memory.recent.is_empty()
        {
            self.data.translation_memory.recent.remove(0);
        }
        if !self.data.translation_memory.is_valid() {
            self.data.translation_memory.last_ret = None;
        }
    }

    fn translate_all_fallback(&self, original: &str) -> Option<String> {
        if original.is_empty()
            || self
                .data
                .translation_memory
                .last_ret
                .as_ref()
                .is_some_and(|value| !value.is_empty() && original.contains(value))
        {
            return None;
        }
        for item in self.data.translation_memory.recent.iter().rev() {
            if original.contains(&item.original)
                && let Some(translated) = self.translation_lookup(item.table.name(), &item.original)
            {
                return Some(original.replace(&item.original, translated));
            }
        }
        static DIGITS: std::sync::OnceLock<::regex::Regex> = std::sync::OnceLock::new();
        let stripped = DIGITS
            .get_or_init(|| ::regex::Regex::new(r"\d+").expect("valid digit regex"))
            .replace_all(original, |digits: &::regex::Captures<'_>| {
                digits[0]
                    .chars()
                    .filter(|character| *character as u32 > 0xffff)
                    .collect::<String>()
            })
            .into_owned()
            .replace(['【', '】', '[', ']', '『', '』'], "")
            .replace("LV", "");
        if stripped.is_empty() {
            return None;
        }
        self.translation_lookup("ALL", &stripped)
            .map(|translated| original.replace(&stripped, translated))
    }
}

fn utf16_contains(value: &[u16], needle: &str) -> bool {
    let needle: Vec<_> = needle.encode_utf16().collect();
    !needle.is_empty() && value.windows(needle.len()).any(|window| window == needle)
}

fn utf16_replace(value: &[u16], needle: &str, replacement: &str) -> Option<brera_core::EraString> {
    let needle: Vec<_> = needle.encode_utf16().collect();
    if needle.is_empty() {
        return None;
    }
    let replacement: Vec<_> = replacement.encode_utf16().collect();
    let mut result = Vec::with_capacity(value.len());
    let mut cursor = 0;
    let mut found = false;
    while cursor < value.len() {
        if cursor + needle.len() <= value.len() && value[cursor..cursor + needle.len()] == needle {
            result.extend(&replacement);
            cursor += needle.len();
            found = true;
        } else {
            result.push(value[cursor]);
            cursor += 1;
        }
    }
    found.then(|| brera_core::EraString::from_utf16(result))
}
