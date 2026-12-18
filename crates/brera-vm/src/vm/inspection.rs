use super::*;

impl Vm {
    fn set_initial_variable(&mut self, variable: VariableId, value: InitialValue) {
        let Some(initial) = self
            .program
            .initial_variables
            .iter()
            .rev()
            .find(|initial| initial.variable == variable && initial.indices.is_empty())
        else {
            return;
        };
        if self
            .host_initial_values
            .get(&variable)
            .unwrap_or(&initial.value)
            == &value
        {
            return;
        }
        self.host_initial_values.insert(variable, value);
    }

    pub fn inspect(&self) -> Vec<(String, Value)> {
        self.inspect_page(0, usize::MAX, &[]).0
    }

    pub fn inspect_page(
        &self,
        offset: usize,
        limit: usize,
        filters: &[String],
    ) -> (Vec<(String, Value)>, bool) {
        if limit == 0 {
            return (Vec::new(), false);
        }
        let mut exact = Vec::new();
        let mut sampled_filters = Vec::new();
        for filter in filters {
            let direct = self
                .mutation_variable(filter)
                .ok()
                .and_then(|(id, indices)| {
                    let layout = &self.program.variable_layouts[id as usize];
                    let expected = layout.dimensions.len() + usize::from(layout.character);
                    if expected == 0 || indices.len() != expected {
                        return None;
                    }
                    let indices = self.mutation_indices(id, indices, filter).ok()?;
                    let name = variable_key(&self.program.variables[id as usize], &indices);
                    let value = self.inspect_variable(&name)?;
                    Some((name, value))
                });
            if let Some(row) = direct {
                if !exact.iter().any(|(name, _)| name == &row.0) {
                    exact.push(row);
                }
            } else {
                sampled_filters.push(filter.to_uppercase());
            }
        }
        let exact_only = !filters.is_empty() && sampled_filters.is_empty();
        let filters = sampled_filters;
        let matches = |name: &str| {
            filters.is_empty() || {
                let upper = name.to_uppercase();
                filters.iter().any(|filter| upper.contains(filter))
            }
        };
        let may_match_index = |name: &str| {
            let upper = name.to_uppercase();
            let index_chars = |text: &str| {
                text.bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b':' | b',' | b'-'))
            };
            filters.iter().any(|filter| {
                index_chars(filter)
                    || filter.split_once(':').is_some_and(|(prefix, suffix)| {
                        upper.ends_with(prefix) && index_chars(suffix)
                    })
            })
        };
        let mut values = Vec::with_capacity(limit.min(256));
        let mut seen = 0usize;
        macro_rules! emit {
            ($name:expr, $value:expr) => {{
                if seen >= offset {
                    if values.len() == limit {
                        return (values, true);
                    }
                    values.push(($name, $value));
                }
                seen = seen.saturating_add(1);
            }};
        }
        let exact_names = exact
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<HashSet<_>>();
        for (name, value) in exact {
            emit!(name, value);
        }
        if exact_only {
            return (values, false);
        }
        macro_rules! emit_scanned {
            ($name:expr, $value:expr) => {{
                let name = $name;
                if !exact_names.contains(&name) {
                    emit!(name, $value);
                }
            }};
        }
        for (id, name) in self.program.variables.iter().enumerate() {
            if self.metadata.temporary_variables.contains(&(id as u32)) || !matches(name) {
                continue;
            }
            if let Some(value) = self.inspection_value(id as u32) {
                emit_scanned!(name.clone(), value);
            }
        }
        for (id, entries) in self.data.dense_variables.iter().enumerate() {
            if self.metadata.temporary_variables.contains(&(id as u32)) {
                continue;
            }
            let Some(entries) = entries else { continue };
            let name = &self.program.variables[id];
            let matches_name = matches(name);
            if !matches_name && !may_match_index(name) {
                continue;
            }
            let layout = &self.program.variable_layouts[id];
            let default = default_value(layout.value_type);
            for (flat, value) in entries
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(_, value)| *value != &default)
                .take(32)
            {
                let Some(indices) = unflatten_index(&layout.dimensions, flat) else {
                    continue;
                };
                if indices.is_empty() {
                    continue;
                }
                if matches_name {
                    emit_scanned!(variable_key(name, &indices), value.clone());
                } else {
                    let key = variable_key(name, &indices);
                    if matches(&key) {
                        emit_scanned!(key, value.clone());
                    }
                }
            }
        }
        for (id, name) in self.program.variables.iter().enumerate() {
            let id = id as VariableId;
            if self.metadata.temporary_variables.contains(&id) {
                continue;
            }
            let matches_name = matches(name);
            if !matches_name && !may_match_index(name) {
                continue;
            }
            let Some(entries) = self.data.indexed_variables.variable(id) else {
                continue;
            };
            let mut first = std::collections::BinaryHeap::with_capacity(32);
            let character = self.program.variable_layouts[id as usize].character;
            for indices in entries
                .keys()
                .filter(|indices| character || indices.iter().any(|index| *index != 0))
            {
                let indices = indices.as_slice();
                if first.len() < 32 {
                    first.push(indices);
                } else if first.peek().is_some_and(|largest| indices < *largest) {
                    first.pop();
                    first.push(indices);
                }
            }
            for indices in first.into_sorted_vec() {
                if matches_name {
                    emit_scanned!(variable_key(name, indices), entries[indices].clone());
                } else {
                    let key = variable_key(name, indices);
                    if matches(&key) {
                        emit_scanned!(key, entries[indices].clone());
                    }
                }
            }
        }
        (values, false)
    }

    pub fn inspect_mutation_targets(&self) -> Vec<(String, String)> {
        self.program
            .variables
            .iter()
            .enumerate()
            .filter(|(id, _)| !self.metadata.temporary_variables.contains(&(*id as u32)))
            .filter(|(id, _)| self.program.variable_layouts[*id].character)
            .filter_map(|(id, name)| {
                let indices = self
                    .normalize_variable_indices(id as u32, &[], Span::default())
                    .ok()?;
                Some((name.clone(), variable_key(name, &indices)))
            })
            .collect()
    }

    pub fn inspect_page_mutation_targets(&self, rows: &[(String, Value)]) -> Vec<(String, String)> {
        rows.iter()
            .filter_map(|(name, _)| {
                let (id, indices) = self.mutation_variable(name).ok()?;
                if !indices.is_empty() || !self.program.variable_layouts[id as usize].character {
                    return None;
                }
                let indices = self
                    .normalize_variable_indices(id, &[], Span::default())
                    .ok()?;
                Some((name.clone(), variable_key(name, &indices)))
            })
            .collect()
    }

    pub fn inspect_read_only(&self, rows: &[(String, Value)]) -> Vec<String> {
        rows.iter()
            .filter_map(|(name, _)| {
                let (id, _) = self.mutation_variable(name).ok()?;
                let layout = &self.program.variable_layouts[id as usize];
                (layout.constant
                    || layout.forbidden
                    || layout.reference
                    || layout.computed != ComputedVariable::None)
                    .then(|| name.clone())
            })
            .collect()
    }

    fn inspection_value(&self, id: VariableId) -> Option<Value> {
        let Some(layout) = self.program.variable_layouts.get(id as usize) else {
            return Some(Value::Empty);
        };
        Some(match layout.computed {
            ComputedVariable::CharacterCount => Value::Int(i64::from(self.data.character_count)),
            ComputedVariable::LineCount => {
                Value::Int(self.output.projected_line_count(self.line_count))
            }
            ComputedVariable::IsTimeout => Value::Int(i64::from(self.is_timeout)),
            ComputedVariable::IntMax => Value::Int(i64::MAX),
            ComputedVariable::IntMin => Value::Int(i64::MIN),
            ComputedVariable::RuntimeVersion => Value::String(env!("CARGO_PKG_VERSION").to_owned()),
            _ if layout.character => {
                let indices = self
                    .normalize_variable_indices(id, &[], Span::default())
                    .ok()?;
                self.get(id, &indices).clone()
            }
            _ => self.get(id, &[]).clone(),
        })
    }

    pub fn inspect_frames(&self) -> Vec<(String, Span)> {
        let mut frames = Vec::with_capacity(self.call_stack.len() + 1);
        if let Some(function) = self.current_function {
            let function = self.active_function_at_pc().unwrap_or(function);
            frames.push((
                self.function_name(function),
                if self.pending_expressions.is_empty() {
                    self.frame_span(function, self.pc)
                } else {
                    self.pending_expression_span()
                },
            ));
        }
        frames.extend(self.call_stack.iter().rev().filter_map(|frame| {
            frame.function.map(|function| {
                (
                    self.function_name(function),
                    self.frame_span(function, frame.return_pc),
                )
            })
        }));
        frames
    }

    pub fn inspect_sources(&self) -> Vec<String> {
        self.program.sources.clone()
    }

    pub fn inspect_approximations(&self) -> Vec<ApproximationEvent> {
        self.approximations.clone()
    }

    pub fn inspect_execution(&self) -> ExecutionSummary {
        let functions = self
            .executed_functions
            .iter()
            .enumerate()
            .filter(|(_, executed)| **executed)
            .filter_map(|(id, _)| {
                self.program
                    .functions
                    .get(id)
                    .map(|function| function.name.clone())
            })
            .collect();
        let builtins = self
            .executed_builtins
            .iter()
            .enumerate()
            .filter(|(_, executed)| **executed)
            .filter_map(|(id, _)| BUILTINS.get(id).map(|builtin| builtin.name.to_owned()))
            .collect();
        let mut special_capabilities = self
            .executed_builtins
            .iter()
            .enumerate()
            .filter(|(_, executed)| **executed)
            .filter_map(|(id, _)| BUILTINS.get(id)?.special_capability)
            .map(|capability| capability.name().to_owned())
            .collect::<Vec<_>>();
        special_capabilities.sort();
        special_capabilities.dedup();
        ExecutionSummary {
            functions,
            builtins,
            special_capabilities,
        }
    }

    fn mutation_variable(&self, name: &str) -> Result<(VariableId, Vec<i64>), RuntimeFault> {
        let (normalized, indices) = parse_variable_key(name)?;
        let id = if normalized.contains('@') {
            self.resolve_variable(&normalized)
        } else {
            self.variable_ids
                .get(&self.program.project_config.variable_name_key(&normalized))
                .copied()
        };
        id.map(|id| (id, indices))
            .ok_or_else(|| mutation_fault("E_VARIABLE_NAME", format!("unknown variable {name}")))
    }

    fn mutation_indices(
        &self,
        id: VariableId,
        mut indices: Vec<i64>,
        name: &str,
    ) -> Result<Vec<i64>, RuntimeFault> {
        let layout = &self.program.variable_layouts[id as usize];
        if layout.character {
            return match self.normalize_variable_indices(id, &indices, Span::default()) {
                Ok(indices) => Ok(indices),
                Err(VmEvent::Fault { fault }) => Err(fault),
                Err(_) => unreachable!("index validation only returns faults"),
            };
        }
        if flatten_index(&layout.dimensions, &indices).is_none() {
            return Err(mutation_fault(
                "E_INDEX_RANGE",
                format!("array index for {name} is out of range"),
            ));
        }
        indices.resize(layout.dimensions.len(), 0);
        Ok(indices)
    }

    pub fn inspect_variable(&self, name: &str) -> Option<Value> {
        let (id, indices) = self.mutation_variable(name).ok()?;
        let layout = &self.program.variable_layouts[id as usize];
        if layout.forbidden || layout.reference || layout.computed != ComputedVariable::None {
            return None;
        }
        let indices = self.mutation_indices(id, indices, name).ok()?;
        Some(self.get(id, &indices).clone())
    }

    pub fn mutate_variables(&mut self, changes: &[(String, Value)]) -> Result<(), RuntimeFault> {
        let mut targets = Vec::with_capacity(changes.len());
        let mut seen = HashSet::with_capacity(changes.len());
        for (name, value) in changes {
            let (id, indices) = self.mutation_variable(name)?;
            let layout = &self.program.variable_layouts[id as usize];
            if layout.constant {
                return Err(mutation_fault(
                    "E_CONST_WRITE",
                    format!("cannot assign to CONST variable {name}"),
                ));
            }
            if layout.forbidden {
                return Err(mutation_fault(
                    "E_FORBIDDEN_VARIABLE",
                    format!("variable {name} is prohibited by VariableSize.csv"),
                ));
            }
            if layout.reference {
                return Err(mutation_fault(
                    "E_REFERENCE_WRITE",
                    format!("reference variable {name} cannot be edited directly"),
                ));
            }
            if layout.computed != ComputedVariable::None {
                return Err(mutation_fault(
                    "E_COMPUTED_WRITE",
                    format!("computed variable {name} is read-only"),
                ));
            }
            if !matches!(
                (layout.value_type, value),
                (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
            ) {
                return Err(mutation_fault(
                    "E_ASSIGN_TYPE",
                    format!("value type does not match variable {name}"),
                ));
            }
            let indices = self.mutation_indices(id, indices, name)?;
            if !seen.insert((id, indices.clone())) {
                return Err(mutation_fault(
                    "E_VARIABLE_DUPLICATE",
                    format!("variable {name} occurs more than once"),
                ));
            }
            targets.push((id, indices, value.clone()));
        }
        for (id, indices, value) in targets {
            self.set_internal(id, indices, value);
        }
        Ok(())
    }

    pub fn initialize_host_variables(
        &mut self,
        changes: &[(String, Value)],
    ) -> Result<(), RuntimeFault> {
        for (name, value) in changes {
            if !name.eq_ignore_ascii_case("DRAWLINESTR") {
                return Err(mutation_fault(
                    "E_HOST_VARIABLE",
                    format!("{name} is not initialized by the host"),
                ));
            }
            let Some(id) = self.variable_ids.get("DRAWLINESTR").copied() else {
                return Err(mutation_fault(
                    "E_VARIABLE_NAME",
                    "unknown variable DRAWLINESTR".into(),
                ));
            };
            let Value::Text(value) = value else {
                return Err(mutation_fault(
                    "E_ASSIGN_TYPE",
                    "DRAWLINESTR requires a string value".into(),
                ));
            };
            self.set_initial_variable(id, InitialValue::String(value.to_string_lossy()));
            self.set_internal(id, Vec::new(), Value::String(value.clone()));
        }
        Ok(())
    }

    pub(super) fn record_approximation(&mut self, builtin: &str, reason: &str, span: Span) {
        if let Some(event) = self
            .approximations
            .iter_mut()
            .find(|event| event.builtin == builtin && event.reason == reason && event.span == span)
        {
            event.count = event.count.saturating_add(1);
            return;
        }
        self.approximations.push(ApproximationEvent {
            builtin: builtin.into(),
            reason: reason.into(),
            span,
            count: 1,
        });
    }

    pub(super) fn function_name(&self, function: u32) -> String {
        self.program
            .function(function)
            .map_or_else(|| format!("#{function}"), |function| function.name.clone())
    }

    pub(super) fn frame_span(&self, function: u32, pc: u32) -> Span {
        let Some(function) = self.program.function(function) else {
            return Span::default();
        };
        let previous = pc.saturating_sub(1).max(function.entry);
        self.program
            .code
            .get(previous as usize)
            .or_else(|| self.program.code.get(function.entry as usize))
            .map_or(Span::line(function.source, 1, 0), Instruction::span)
    }

    fn active_function_at_pc(&self) -> Option<u32> {
        let pc = self.pc.saturating_sub(1);
        self.program
            .functions
            .iter()
            .filter(|function| function.callable && function.entry <= pc)
            .max_by_key(|function| function.entry)
            .map(|function| function.id)
    }
}

fn default_value(value_type: ValueType) -> Value {
    match value_type {
        ValueType::Integer => Value::Int(0),
        ValueType::String => Value::String(String::new()),
    }
}

fn variable_key(name: &str, indices: &[i64]) -> String {
    format!(
        "{name}:{}",
        indices
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn parse_variable_key(name: &str) -> Result<(String, Vec<i64>), RuntimeFault> {
    let (base, suffix) = name.trim().split_once(':').unwrap_or((name.trim(), ""));
    let indices = if suffix.is_empty() {
        Vec::new()
    } else {
        suffix
            .split(',')
            .map(|index| {
                index.trim().parse::<i64>().map_err(|_| {
                    mutation_fault(
                        "E_INDEX_PARSE",
                        format!("invalid array index in variable {name}"),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok((base.trim().to_owned(), indices))
}

fn mutation_fault(code: &str, message: String) -> RuntimeFault {
    RuntimeFault {
        code: code.into(),
        message: message.into(),
        span: Span::default(),
        function: None,
        frames: Box::new([]),
        variable: None,
        indices: Box::new([]),
    }
}

#[cfg(test)]
mod tests {
    use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};

    use super::*;

    fn vm(source: &str) -> Vm {
        let program = compile_bundle(ProgramBundle {
            profile: CompatibilityProfile::EmuEe,
            sources: vec![ProgramSource {
                path: "mutation.erb".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .expect("compile mutation fixture");
        Vm::new(program)
    }

    #[test]
    fn inspection_exact_array_filter_and_read_only_rows() {
        let mut vm = vm(
            "#DIM TINY, 50\n#DIM SPARSE, 1000000\n#DIM CONST LOCKVALUE, 2 = 1, 2\n@SYSTEM_TITLE\nFOR LOCAL, 1, 41\nTINY:LOCAL = LOCAL\nSPARSE:LOCAL = LOCAL\nNEXT\nINPUT\nRETURN\n",
        );
        assert!((0..100).any(|_| matches!(vm.run(1000), VmEvent::NeedInput { .. })));
        for name in ["TINY:33", "SPARSE:33"] {
            let (rows, more) = vm.inspect_page(0, 100, &[name.into()]);
            assert_eq!(rows, vec![(name.into(), Value::Int(33))]);
            assert!(!more);
        }
        let (rows, _) = vm.inspect_page(0, 100, &["TINY:49".into()]);
        assert_eq!(rows, vec![("TINY:49".into(), Value::Int(0))]);
        let (rows, _) = vm.inspect_page(0, 100, &["TINY:33".into(), "TINY".into()]);
        assert_eq!(rows.iter().filter(|(name, _)| name == "TINY:33").count(), 1);
        assert!(rows.iter().any(|(name, _)| name == "TINY:1"));
        let (rows, _) = vm.inspect_page(0, 100, &["LOCKVALUE".into(), "CHARANUM".into()]);
        let read_only = vm.inspect_read_only(&rows);
        assert!(read_only.contains(&"LOCKVALUE".to_owned()));
        assert!(read_only.contains(&"CHARANUM".to_owned()));
    }

    #[test]
    fn inspection_pages_preserve_order_filter_and_character_targets() {
        let mut vm = vm(
            "#DIM CHARADATA TAG, 3\n#DIM SCORE, 50\n#DIM SPARSE, 1000000\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nTAG:0:2 = 42\nTAG:1:0 = 17\nSCORE:2 = 5\nSPARSE:999999 = 9\nINPUT\nRETURN\n",
        );
        assert!((0..10).any(|_| matches!(vm.run(100), VmEvent::NeedInput { .. })));
        let all = vm.inspect();
        let targets = vm
            .inspect_mutation_targets()
            .into_iter()
            .collect::<HashMap<_, _>>();
        assert!(targets.contains_key("TAG"));
        for filters in [
            vec![],
            vec!["tAg"],
            vec!["2"],
            vec!["ag:1", "score"],
            vec!["é99"],
        ] {
            let filters: Vec<String> = filters.into_iter().map(str::to_owned).collect();
            let expected = all
                .iter()
                .filter(|(name, _)| {
                    filters.is_empty()
                        || filters
                            .iter()
                            .any(|filter| name.to_uppercase().contains(&filter.to_uppercase()))
                })
                .cloned()
                .collect::<Vec<_>>();
            let mut pages = Vec::new();
            loop {
                let (page, more) = vm.inspect_page(pages.len(), 7, &filters);
                let page_targets = vm.inspect_page_mutation_targets(&page);
                for (name, target) in page_targets {
                    assert_eq!(targets.get(&name), Some(&target));
                }
                pages.extend(page);
                if !more {
                    break;
                }
            }
            assert_eq!(pages, expected);
        }
        assert!(vm.inspect_page(0, 0, &[]).0.is_empty());
    }

    #[test]
    fn editor_mutation_is_typed_and_atomic() {
        let mut vm = vm(
            "#DIM SCORE\n#DIM SCORES, 4\n#DIMS NAME\n#DIM CONST LOCKED = 7\n@SYSTEM_TITLE\nRETURN\n",
        );
        vm.mutate_variables(&[
            ("SCORE".into(), Value::Int(42)),
            ("SCORES:2".into(), Value::Int(8)),
            ("NAME".into(), Value::String("Subject")),
        ])
        .expect("mutate variables");
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("SCORE"), Some(&Value::Int(42)));
        assert_eq!(values.get("SCORES:2"), Some(&Value::Int(8)));
        assert_eq!(values.get("NAME"), Some(&Value::String("Subject")));

        let error = vm
            .mutate_variables(&[
                ("SCORE".into(), Value::Int(99)),
                ("LOCKED".into(), Value::Int(1)),
            ])
            .expect_err("CONST mutation must fail");
        assert_eq!(error.code, "E_CONST_WRITE");
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("SCORE"), Some(&Value::Int(42)));
    }

    #[test]
    fn editor_mutation_checks_unmaterialized_array_bounds_before_writing() {
        let mut vm = vm("#DIM SCORE\n#DIM VALUES, 1000000\n@SYSTEM_TITLE\nINPUT\nRETURN\n");
        for name in ["SCORE:1", "VALUES:1000000", "VALUES:-1", "VALUES:0,0"] {
            let error = vm
                .mutate_variables(&[(name.into(), Value::Int(9))])
                .expect_err("invalid mutation must fail before creating a cell");
            assert_eq!(error.code, "E_INDEX_RANGE", "{name}");
        }
        vm.mutate_variables(&[("VALUES:999999".into(), Value::Int(7))])
            .expect("last sparse cell is valid");
        let error = vm
            .mutate_variables(&[
                ("VALUES:999999".into(), Value::Int(8)),
                ("VALUES:1000000".into(), Value::Int(9)),
            ])
            .expect_err("a rejected batch must leave valid cells unchanged");
        assert_eq!(error.code, "E_INDEX_RANGE");
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("VALUES:999999"), Some(&Value::Int(7)));
        Vm::restore(vm.program.clone(), vm.snapshot()).expect("mutations preserve snapshot bounds");
        let error = vm
            .mutate_variables(&[
                ("SCORE".into(), Value::Int(1)),
                ("SCORE:0".into(), Value::Int(2)),
            ])
            .expect_err("aliases of the same cell are duplicate mutations");
        assert_eq!(error.code, "E_VARIABLE_DUPLICATE");
    }

    #[test]
    fn editor_mutation_normalizes_and_checks_character_indices() {
        let mut vm =
            vm("#DIM CHARADATA TAG, 2\n@SYSTEM_TITLE\nADDVOIDCHARA\nTARGET = 0\nINPUT\nRETURN\n");
        for _ in 0..10 {
            if matches!(vm.run(100), VmEvent::NeedInput { .. }) {
                break;
            }
        }
        assert_eq!(vm.data.character_count, 1);
        for name in ["TAG:1,0", "TAG:0,2", "TAG:-1,0", "TAG:0,0,0"] {
            vm.mutate_variables(&[(name.into(), Value::Int(9))])
                .expect_err("invalid character mutation must fail");
        }
        vm.mutate_variables(&[("TAG:1".into(), Value::Int(7))])
            .expect("shorthand uses the current character");
        assert_eq!(vm.get(vm.variable_ids["TAG"], &[0, 1]), &Value::Int(7));
        let error = vm
            .mutate_variables(&[
                ("TAG:1".into(), Value::Int(8)),
                ("TAG:0,1".into(), Value::Int(9)),
            ])
            .expect_err("character shorthand aliases are duplicate mutations");
        assert_eq!(error.code, "E_VARIABLE_DUPLICATE");
        Vm::restore(vm.program.clone(), vm.snapshot())
            .expect("character mutations preserve snapshot bounds");
    }

    #[test]
    fn inspection_mutation_targets_pin_character_coordinates() {
        let mut vm = vm(
            "#DIM CHARADATA TAG, 2\n#DIM SCORE\n@SYSTEM_TITLE\nADDVOIDCHARA\nADDVOIDCHARA\nTARGET = 1\nTAG:0:0 = 42\nTAG:1:0 = 42\nINPUT\nRETURN\n",
        );
        assert!((0..10).any(|_| matches!(vm.run(100), VmEvent::NeedInput { .. })));
        let targets = vm
            .inspect_mutation_targets()
            .into_iter()
            .collect::<HashMap<_, _>>();
        assert_eq!(targets.get("TAG").map(String::as_str), Some("TAG:1,0"));
        assert!(!targets.contains_key("SCORE"));
        vm.mutate_variables(&[("TARGET".into(), Value::Int(0))])
            .unwrap();
        vm.mutate_variables(&[(targets["TAG"].clone(), Value::Int(99))])
            .unwrap();
        assert_eq!(vm.get(vm.variable_ids["TAG"], &[0, 0]), &Value::Int(42));
        assert_eq!(vm.get(vm.variable_ids["TAG"], &[1, 0]), &Value::Int(99));
        assert_eq!(
            vm.inspect_mutation_targets()
                .into_iter()
                .collect::<HashMap<_, _>>()
                .get("TAG")
                .map(String::as_str),
            Some("TAG:0,0")
        );
        vm.delete_characters(vec![1], Span::default()).unwrap();
        let result = vm.mutate_variables(&[
            ("SCORE".into(), Value::Int(7)),
            (targets["TAG"].clone(), Value::Int(100)),
        ]);
        assert!(result.is_err());
        assert_eq!(vm.get(vm.variable_ids["SCORE"], &[]), &Value::Int(0));
    }

    #[test]
    fn host_initialization_only_updates_draw_line_string() {
        let mut vm = vm("#DIM CONST LOCKED = 7\n@SYSTEM_TITLE\nRETURN\n");
        let program_ptr = std::sync::Arc::as_ptr(&vm.program);
        let runtime_variable_id = vm.dynamic_variables.intern("host-test-variable");
        let runtime_string_id = vm.dynamic_strings.intern("host-test-runtime");
        vm.initialize_host_variables(&[("drawlinestr".into(), Value::String("--------"))])
            .expect("initialize display constant");
        assert_eq!(std::sync::Arc::as_ptr(&vm.program), program_ptr);
        assert_eq!(
            vm.dynamic_strings.get(runtime_string_id),
            Some("host-test-runtime")
        );
        assert_eq!(
            vm.dynamic_variables.get(runtime_variable_id),
            Some("host-test-variable")
        );
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("DRAWLINESTR"), Some(&Value::String("--------")));
        vm.reset_data_variables()
            .expect("RESETDATA initializers must remain valid");
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("DRAWLINESTR"), Some(&Value::String("--------")));

        let snapshot = vm.snapshot();
        let mut restored = Vm::restore(vm.program.clone(), snapshot).expect("restore host state");
        restored
            .reset_data_variables()
            .expect("restored RESETDATA initializers must remain valid");
        let values = restored.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("DRAWLINESTR"), Some(&Value::String("--------")));

        let error = vm
            .initialize_host_variables(&[("LOCKED".into(), Value::Int(0))])
            .expect_err("other constants must remain protected");
        assert_eq!(error.code, "E_HOST_VARIABLE");
    }

    #[test]
    fn host_initialization_keeps_shared_program_copy_on_write() {
        let mut runtime = vm("@SYSTEM_TITLE\nRETURN\n");
        let shared = runtime.program.clone();
        let before = shared.initial_variables.clone();
        let variable_id = runtime.dynamic_variables.intern("host-test-variable");
        runtime
            .initialize_host_variables(&[("DRAWLINESTR".into(), Value::String("--------"))])
            .expect("initialize display constant");
        assert_eq!(shared.initial_variables, before);
        assert_eq!(
            runtime.dynamic_variables.get(variable_id),
            Some("host-test-variable")
        );
    }

    #[test]
    fn reset_data_reapplies_declaration_initializers() {
        let mut vm = vm("#DIM ZERO = 0\n\
             #DIM NAME_INDEX = 2\n\
             #DIM CALLNAME_INDEX = 3\n\
             #DIM VALUES, 3 = 4, 5, 6\n\
             @SYSTEM_TITLE\n\
             RETURN\n");
        vm.mutate_variables(&[
            ("NAME_INDEX".into(), Value::Int(9)),
            ("CALLNAME_INDEX".into(), Value::Int(9)),
            ("VALUES:2".into(), Value::Int(9)),
        ])
        .expect("mutate initialized variables");

        vm.reset_data_variables()
            .expect("RESETDATA initializers must remain valid");

        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("ZERO"), Some(&Value::Int(0)));
        assert_eq!(values.get("NAME_INDEX"), Some(&Value::Int(2)));
        assert_eq!(values.get("CALLNAME_INDEX"), Some(&Value::Int(3)));
        let array = vm.variable_ids["VALUES"];
        assert_eq!(vm.get(array, &[0]), &Value::Int(4));
        assert_eq!(vm.get(array, &[1]), &Value::Int(5));
        assert_eq!(vm.get(array, &[2]), &Value::Int(6));
    }

    #[test]
    fn reset_data_preserves_private_dynamic_values() {
        let mut vm =
            vm("@SYSTEM_TITLE\nVARI VALUE = 1\nVALUE = 9\nRESETDATA\nPRINTVL VALUE\nRETURN\n");
        let VmEvent::OutputBatch { ops } = vm.run(100) else {
            panic!("RESETDATA did not produce output");
        };
        assert!(ops.iter().any(|op| {
            matches!(
                op,
                OutputOp::Text { text } if text.to_string_lossy() == "9"
            )
        }));
    }

    #[test]
    fn inspection_reports_computed_character_count() {
        let mut vm = vm("@SYSTEM_TITLE\nRETURN\n");
        vm.append_character(None, 0);
        let values = vm.inspect().into_iter().collect::<HashMap<_, _>>();
        assert_eq!(values.get("CHARANUM"), Some(&Value::Int(1)));
    }
}
