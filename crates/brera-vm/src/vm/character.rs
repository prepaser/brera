use super::*;

impl Vm {
    pub(super) fn ensure_character_capacity(
        &self,
        additional: usize,
        span: Span,
    ) -> Result<(), VmEvent> {
        let count = self.data.character_count as usize;
        if count
            .checked_add(additional)
            .is_none_or(|next| next > crate::MAX_CHARACTERS)
        {
            return Err(self.fault(
                "E_CHARACTER_LIMIT",
                &format!(
                    "character count cannot exceed {} (requested {})",
                    crate::MAX_CHARACTERS,
                    count.saturating_add(additional)
                ),
                span,
            ));
        }
        Ok(())
    }

    pub(super) fn character_template(
        &self,
        no: i64,
        special: bool,
    ) -> Option<&brera_core::LinkedCharacterTemplate> {
        let index = if !special && !self.program.project_config.sp_characters {
            self.character_templates_by_no
                .get(&(no, false))
                .into_iter()
                .chain(self.character_templates_by_no.get(&(no, true)))
                .min()
        } else {
            self.character_templates_by_no.get(&(no, special))
        };
        index.and_then(|index| self.program.character_templates.get(*index))
    }

    pub(super) fn add_character(
        &mut self,
        no: i64,
        special: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(template) = self.character_template(no, special).cloned() else {
            return Err(self.fault(
                "E_CHARACTER_TEMPLATE",
                &format!("character template number {no} is not defined"),
                span,
            ));
        };
        self.ensure_character_capacity(1, span)?;
        self.append_character(Some(template), no);
        Ok(())
    }

    pub(super) fn add_character_from_csv_no(
        &mut self,
        csv_no: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        self.ensure_character_capacity(1, span)?;
        let template = self
            .character_templates_by_csv_no
            .get(&csv_no)
            .and_then(|index| self.program.character_templates.get(*index))
            .cloned();
        let no = template.as_ref().map_or(0, |template| template.no);
        self.append_character(template, no);
        Ok(())
    }

    pub(super) fn append_character(
        &mut self,
        template: Option<brera_core::LinkedCharacterTemplate>,
        no: i64,
    ) {
        if self.data.character_count as usize >= crate::MAX_CHARACTERS {
            return;
        }
        let slot = i64::from(self.data.character_count);
        self.initialize_character_defaults(self.data.character_count);
        if let Some(variable) = self.variable_ids.get("NO").copied() {
            self.set_internal(variable, vec![slot], Value::Int(no));
        }
        if let Some(template) = template {
            if template.special
                && let Some(cflag) = self.variable_ids.get("CFLAG").copied()
            {
                self.set_internal(cflag, vec![slot, 0], Value::Int(1));
            }
            self.data.indexed_variables.reserve(template.values.len());
            for initial in template.values {
                let mut indices = Vec::with_capacity(initial.indices.len() + 1);
                indices.push(slot);
                indices.extend(initial.indices.iter().copied());
                let value = match initial.value {
                    InitialValue::Int(value) => Value::Int(value),
                    InitialValue::String(value) => Value::String(value),
                };
                self.set_internal(initial.variable, indices.clone(), value.clone());
                if self
                    .program
                    .variables
                    .get(initial.variable as usize)
                    .is_some_and(|name| name == "MAXBASE")
                    && let Some(base) = self.variable_ids.get("BASE").copied()
                {
                    self.set_internal(base, indices, value);
                }
            }
        }
        self.data.character_count += 1;
    }

    pub(super) fn initialize_character_defaults(&mut self, slot: u32) {
        let default = self.program.project_config.relation_default;
        if default == 0 {
            return;
        }
        let Some(relation) = self.variable_ids.get("RELATION").copied() else {
            return;
        };
        let length = self
            .program
            .variable_layouts
            .get(relation as usize)
            .and_then(|layout| layout.dimensions.first())
            .copied()
            .unwrap_or(0);
        for index in 0..length {
            self.set_internal(
                relation,
                vec![i64::from(slot), i64::from(index)],
                Value::Int(default),
            );
        }
    }

    pub(super) fn find_character(&self, csv_no: i64, special: Option<bool>) -> Option<u32> {
        let no = self.variable_ids.get("NO").copied()?;
        let cflag = self.variable_ids.get("CFLAG").copied();
        (0..self.data.character_count).find(|slot| {
            let slot = i64::from(*slot);
            if self.get(no, &[slot]).as_int() != csv_no {
                return false;
            }
            special.is_none_or(|expected| {
                cflag
                    .map(|variable| self.get(variable, &[slot, 0]).as_int() != 0)
                    .unwrap_or(false)
                    == expected
            })
        })
    }

    pub(super) fn validate_character(&self, slot: i64, span: Span) -> Result<u32, VmEvent> {
        u32::try_from(slot)
            .ok()
            .filter(|slot| *slot < self.data.character_count)
            .ok_or_else(|| {
                self.fault(
                    "E_CHARACTER_RANGE",
                    &format!("character slot {slot} is out of range"),
                    span,
                )
            })
    }

    pub(super) fn append_character_copy(&mut self, source: i64, span: Span) -> Result<(), VmEvent> {
        let source = self.validate_character(source, span)?;
        self.ensure_character_capacity(1, span)?;
        let destination = self.data.character_count;
        self.copy_character_data(source, destination);
        self.data.character_count += 1;
        Ok(())
    }

    pub(super) fn copy_character(
        &mut self,
        source: i64,
        destination: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        let source = self.validate_character(source, span)?;
        let destination = self.validate_character(destination, span)?;
        if source != destination {
            self.copy_character_data(source, destination);
        }
        Ok(())
    }

    pub(super) fn copy_character_data(&mut self, source: u32, destination: u32) {
        self.clear_array_find_cache();
        character_store::copy(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
            source,
            destination,
        );
        character_store::copy_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
            source,
            destination,
        );
    }

    pub(super) fn delete_characters(&mut self, slots: Vec<i64>, span: Span) -> Result<(), VmEvent> {
        let mut slots = slots
            .into_iter()
            .map(|slot| self.validate_character(slot, span))
            .collect::<Result<Vec<_>, _>>()?;
        slots.sort_unstable();
        if slots.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(self.fault(
                "E_CHARACTER_DUPLICATE",
                "DELCHARA contains a duplicate slot",
                span,
            ));
        }
        character_store::delete(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
            &slots,
        );
        character_store::delete_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
            &slots,
        );
        self.clear_array_find_cache();
        self.data.character_count -= slots.len() as u32;
        Ok(())
    }

    pub(super) fn clear_characters(&mut self) {
        self.clear_array_find_cache();
        character_store::clear(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
        );
        character_store::clear_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
        );
        self.data.character_count = 0;
    }

    pub(super) fn pickup_characters(&mut self, slots: &[u32]) {
        let tracked = ["TARGET", "ASSI", "MASTER"].map(|name| {
            self.program
                .variables
                .iter()
                .position(|variable| variable == name)
                .map(|variable| {
                    let variable = variable as u32;
                    (variable, self.get(variable, &[]).as_int())
                })
        });
        character_store::retain(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
            slots,
        );
        character_store::retain_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
            slots,
        );
        self.clear_array_find_cache();
        self.data.character_count = self.data.character_count.min(slots.len() as u32);
        for (variable, old_slot) in tracked.into_iter().flatten() {
            let new_slot = u32::try_from(old_slot)
                .ok()
                .and_then(|old_slot| slots.iter().position(|slot| *slot == old_slot))
                .map_or(-1, |slot| slot as i64);
            self.set_internal(variable, vec![0], Value::Int(new_slot));
        }
    }

    pub(super) fn sort_characters(
        &mut self,
        variable: VariableId,
        indices: &[i64],
        descending: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        if self.data.character_count <= 1 {
            return Ok(());
        }
        let variable = self.resolve_reference_checked(variable, span)?;
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            return Err(self.fault("E_VARIABLE_ID", "invalid variable id", span));
        };
        if !layout.character
            || layout.forbidden
            || layout.computed != ComputedVariable::None
            || !matches!(
                indices.len().checked_sub(layout.dimensions.len()),
                Some(0 | 1)
            )
        {
            return Err(self.fault(
                "E_SORTCHARA_KEY",
                "SORTCHARA key must fully index a character variable",
                span,
            ));
        }
        let element_indices = &indices[indices.len() - layout.dimensions.len()..];
        if element_indices
            .iter()
            .zip(&layout.dimensions)
            .any(|(&index, &size)| index < 0 || index >= i64::from(size))
        {
            return Err(self.fault(
                "E_SORTCHARA_INDEX",
                "SORTCHARA key index is out of range",
                span,
            ));
        }

        let tracked = ["MASTER", "TARGET", "ASSI"].map(|name| {
            self.resolve_variable(name)
                .map(|variable| (variable, self.get(variable, &[]).as_int()))
        });
        let master = tracked[0]
            .and_then(|(_, slot)| u32::try_from(slot).ok())
            .filter(|slot| *slot < self.data.character_count);
        if master.is_some() && self.data.character_count <= 2 {
            return Ok(());
        }

        let mut keyed = (0..self.data.character_count)
            .filter(|slot| Some(*slot) != master)
            .map(|slot| {
                let mut key_indices = Vec::with_capacity(indices.len());
                key_indices.push(i64::from(slot));
                key_indices.extend_from_slice(element_indices);
                (slot, self.get(variable, &key_indices).clone())
            })
            .collect::<Vec<_>>();
        keyed.sort_by(|(left_slot, left), (right_slot, right)| {
            let order = compare_values(left, right);
            let order = if descending { order.reverse() } else { order };
            order.then_with(|| left_slot.cmp(right_slot))
        });
        let mut order = keyed.into_iter().map(|(slot, _)| slot).collect::<Vec<_>>();
        if let Some(master) = master {
            order.insert(master as usize, master);
        }
        character_store::retain(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
            &order,
        );
        character_store::retain_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
            &order,
        );
        self.clear_array_find_cache();

        for (variable, old_slot) in tracked.into_iter().skip(1).flatten() {
            if let Some(new_slot) = u32::try_from(old_slot)
                .ok()
                .filter(|slot| *slot < self.data.character_count)
                .and_then(|slot| order.iter().position(|candidate| *candidate == slot))
            {
                self.set_internal(variable, Vec::new(), Value::Int(new_slot as i64));
            }
        }
        Ok(())
    }

    pub(super) fn update_parameters(
        &mut self,
        character: i64,
        character_values: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        let names = if character_values {
            ["CUP", "CDOWN"]
        } else {
            ["UP", "DOWN"]
        };
        let [Some(up), Some(down), Some(palam), Some(palam_name)] = [
            self.resolve_variable(names[0]),
            self.resolve_variable(names[1]),
            self.resolve_variable("PALAM"),
            self.resolve_variable("PALAMNAME"),
        ] else {
            return Err(self.fault(
                "E_UPCHECK_VARIABLE",
                "UPCHECK variables are unavailable",
                span,
            ));
        };
        let valid_character = character >= 0 && character < i64::from(self.data.character_count);
        if character_values && !valid_character {
            return Ok(());
        }

        let length = [up, down, palam]
            .into_iter()
            .filter_map(|variable| {
                self.program
                    .variable_layouts
                    .get(variable as usize)
                    .and_then(|layout| layout.dimensions.first())
                    .copied()
            })
            .min()
            .unwrap_or(0) as usize;
        if valid_character {
            for index in 0..length {
                let index = index as i64;
                let character_indices = [character, index];
                let plain_indices = [index];
                let delta_indices = if character_values {
                    character_indices.as_slice()
                } else {
                    plain_indices.as_slice()
                };
                let increase = self.get(up, delta_indices).as_int();
                let decrease = self.get(down, delta_indices).as_int();
                if increase <= 0 && decrease <= 0 {
                    continue;
                }
                let current = self.get(palam, &character_indices).as_int();
                let updated = current.wrapping_add(increase).wrapping_sub(decrease);
                self.set_internal(palam, character_indices.into(), Value::Int(updated));
                if (!self.skip_display && !self.train_control.skip_print) || self.no_skip_depth != 0
                {
                    let name = self.get(palam_name, &[index]).as_string();
                    let mut text = format!("{name} {current}");
                    if increase > 0 {
                        let _ = write!(text, "+{increase}");
                    }
                    if decrease > 0 {
                        let _ = write!(text, "-{decrease}");
                    }
                    let _ = write!(text, "={updated}");
                    self.output.push(OutputOp::Text { text: text.into() });
                    self.output.push(OutputOp::Newline);
                }
            }
        }

        for variable in [up, down] {
            let clear_length = self
                .program
                .variable_layouts
                .get(variable as usize)
                .and_then(|layout| layout.dimensions.first())
                .copied()
                .unwrap_or(0);
            for index in 0..clear_length {
                let indices = if character_values {
                    vec![character, i64::from(index)]
                } else {
                    vec![i64::from(index)]
                };
                self.set_internal(variable, indices, Value::Int(0));
            }
        }
        Ok(())
    }

    pub(super) fn swap_characters(
        &mut self,
        left: i64,
        right: i64,
        span: Span,
    ) -> Result<(), VmEvent> {
        let left = self.validate_character(left, span)?;
        let right = self.validate_character(right, span)?;
        if left == right {
            return Ok(());
        }
        character_store::swap(
            &self.program.variable_layouts,
            &mut self.data.indexed_variables,
            left,
            right,
        );
        character_store::swap_defaults(
            &self.program.variable_layouts,
            &mut self.data.sparse_defaults,
            left,
            right,
        );
        self.clear_array_find_cache();
        Ok(())
    }
}
