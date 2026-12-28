use super::*;
use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};

const MAX_DYNAMIC_FUNCTION_KEY_BYTES: usize = 64 * 1024;
pub(super) const INVALID_DYNAMIC_EXPRESSION: &str = "expression failed validation: incompatible type, invalid variable indices, invalid argument count, or invalid operand";

pub(super) fn dynamic_call_name(value: &Value) -> Option<Cow<'_, str>> {
    match value {
        Value::Text(EraString::Utf8(text)) => Some(Cow::Borrowed(text)),
        Value::Text(EraString::Utf16(units)) => String::from_utf16(units).ok().map(Cow::Owned),
        Value::Int(value) => Some(Cow::Owned(value.to_string())),
        Value::Empty => Some(Cow::Borrowed("")),
    }
}

pub(super) fn references_internal_variables(
    expression: &ExprCode,
    hidden: &HashSet<VariableId>,
) -> bool {
    let mut found = false;
    brera_core::__internal::visit_variable_references(expression, &mut |variable| {
        found |= hidden.contains(&variable);
    });
    found
}

pub(in crate::vm) enum DynamicCompileError {
    Syntax(brera_core::Diagnostic),
    Limit,
}

impl Vm {
    pub(in crate::vm) fn start_dynamic_varset_arguments(
        &mut self,
        machine: &mut ExpressionMachine,
        source: String,
        target: Arc<VariableTarget>,
        input: DynamicVarSetInput,
        span: Span,
    ) -> Result<(), VmEvent> {
        let has_value = input.value.is_some();
        let has_set_all_dimensions = input.set_all_dimensions.is_some();
        let has_start = input.start.is_some();
        let has_end = input.end.is_some();
        let expressions = input
            .start
            .into_iter()
            .chain(input.end)
            .chain(input.set_all_dimensions)
            .chain(input.value)
            .collect::<Vec<_>>();
        if let Some(expression) = expressions.first().cloned() {
            machine.push(
                expression,
                ExpressionSink::DynamicVarSetArgument {
                    source,
                    target,
                    expressions,
                    next: 1,
                    values: Vec::new(),
                    has_value,
                    has_set_all_dimensions,
                    has_start,
                    has_end,
                },
            );
        } else if let Some(index) = target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::DynamicVarSetIndex {
                    source,
                    target,
                    next: 1,
                    values: Vec::new(),
                    arguments: Vec::new(),
                    has_value,
                    has_set_all_dimensions,
                    has_start,
                    has_end,
                },
            );
        } else {
            self.finish_dynamic_varset(
                machine,
                &source,
                target.variable,
                Vec::new(),
                Vec::new(),
                has_value,
                has_set_all_dimensions,
                has_start,
                has_end,
                span,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::vm) fn finish_dynamic_varset(
        &mut self,
        machine: &mut ExpressionMachine,
        source: &str,
        variable: VariableId,
        raw: Vec<i64>,
        arguments: Vec<Value>,
        has_value: bool,
        has_set_all_dimensions: bool,
        has_start: bool,
        has_end: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (variable, indices) =
            self.resolve_dynamic_varset_target(source, variable, raw, span)?;
        let suspended = self.apply_dynamic_varset(
            machine,
            variable,
            indices,
            arguments,
            has_value,
            has_set_all_dimensions,
            has_start,
            has_end,
            span,
        )?;
        if suspended {
            return Ok(());
        }
        machine
            .push_value(Value::Int(1))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::vm) fn apply_dynamic_varset(
        &mut self,
        machine: &mut ExpressionMachine,
        variable: VariableId,
        indices: Vec<i64>,
        values: Vec<Value>,
        has_value: bool,
        has_set_all_dimensions: bool,
        has_start: bool,
        has_end: bool,
        span: Span,
    ) -> Result<bool, VmEvent> {
        let expected = usize::from(has_value)
            + usize::from(has_set_all_dimensions)
            + usize::from(has_start)
            + usize::from(has_end);
        if values.len() != expected {
            return Err(self.fault(
                "E_EXPR_STATE",
                "VARSETEX continuation has an invalid value count",
                span,
            ));
        }
        let layout = self
            .resolved_layout(variable)
            .cloned()
            .ok_or_else(|| self.fault("E_VARIABLE_ID", "invalid VARSETEX target", span))?;
        let mut next = 0;
        let start = has_start.then(|| {
            let result = values[next].as_int();
            next += 1;
            result
        });
        let end = has_end.then(|| {
            let result = values[next].as_int();
            next += 1;
            result
        });
        let set_all_dimensions = if has_set_all_dimensions {
            let result = values[next].as_int() != 0;
            next += 1;
            result
        } else {
            true
        };
        let value = if has_value {
            values[next].clone()
        } else {
            default_value(&layout)
        };
        if !matches!(
            (layout.value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            return Err(self.fault(
                "E_VARSETEX_VALUE_TYPE",
                "VARSETEX value type does not match its variable",
                span,
            ));
        }

        let character_offset = usize::from(layout.character);
        if layout.dimensions.is_empty() {
            self.set_checked(variable, indices, value, span)?;
            return Ok(false);
        }
        let selected = &indices[character_offset..];
        let last_dimension = i64::from(*layout.dimensions.last().unwrap_or(&0));
        let selected_start =
            if layout.dimensions.len() > 1 && selected.len() == layout.dimensions.len() {
                selected.last().copied().unwrap_or(0)
            } else {
                0
            };
        let first = start.unwrap_or(0).max(selected_start);
        let last = end.unwrap_or(last_dimension);
        if first < 0 || last < first || last > last_dimension {
            return Err(self.fault("E_VARSETEX_RANGE", "invalid VARSETEX range", span));
        }

        let lazy_default_mismatch = self
            .data
            .frame_dense_lengths
            .get(variable as usize)
            .is_some_and(Option::is_some)
            && self
                .data
                .dense_variables
                .get(variable as usize)
                .is_some_and(Option::is_none)
            && self
                .data
                .variables
                .get(variable as usize)
                .is_some_and(|current| *current != default_value(&layout));
        let clear_full_array =
            set_all_dimensions && selected.is_empty() && first == 0 && last == last_dimension;
        let clear_start = (layout.dimensions.len() == 1).then_some(first);
        let clear_end = (layout.dimensions.len() == 1).then_some(last);
        if !has_value
            && value == default_value(&layout)
            && !lazy_default_mismatch
            && (layout.dimensions.len() == 1 || clear_full_array)
            && self
                .data
                .dense_variables
                .get(variable as usize)
                .is_some_and(Option::is_none)
            && self.clear_sparse_varset(
                variable,
                &layout,
                &indices,
                clear_start,
                clear_end,
                span,
            )?
        {
            return Ok(false);
        }

        let mut base = indices[..character_offset].to_vec();
        let prefix_dimensions = &layout.dimensions[..layout.dimensions.len() - 1];
        let prefix_count = if set_all_dimensions {
            prefix_dimensions
                .iter()
                .try_fold(1_usize, |length, dimension| {
                    length.checked_mul(*dimension as usize)
                })
                .ok_or_else(|| {
                    self.fault(
                        "E_VARIABLE_SIZE",
                        "VARSETEX array size overflows usize",
                        span,
                    )
                })?
        } else {
            1
        };
        let range_length = usize::try_from(last - first).map_err(|_| {
            self.fault(
                "E_VARIABLE_SIZE",
                "VARSETEX range exceeds the host index size",
                span,
            )
        })?;
        let work = if set_all_dimensions {
            prefix_count.checked_mul(range_length).ok_or_else(|| {
                self.fault(
                    "E_VARIABLE_SIZE",
                    "VARSETEX write count overflows usize",
                    span,
                )
            })?
        } else {
            range_length
        };
        if work > 256 {
            if !set_all_dimensions {
                base.extend(selected.iter().take(prefix_dimensions.len()).copied());
                base.resize(character_offset + prefix_dimensions.len(), 0);
            }
            machine.push(
                vec![ExprOp::Int(0)].into(),
                ExpressionSink::DynamicVarSetApply {
                    variable,
                    prefix: base,
                    dimensions: if set_all_dimensions {
                        prefix_dimensions.to_vec()
                    } else {
                        Vec::new()
                    },
                    value,
                    first,
                    last,
                    flat: 0,
                    index: first,
                    set_all: set_all_dimensions,
                },
            );
            return Ok(true);
        }
        if set_all_dimensions {
            for flat in 0..prefix_count {
                let mut target = base.clone();
                target.extend(unflatten_index(prefix_dimensions, flat).unwrap_or_default());
                for index in first..last {
                    target.push(index);
                    self.set_checked(variable, target.clone(), value.clone(), span)?;
                    target.pop();
                }
            }
        } else {
            base.extend(selected.iter().take(prefix_dimensions.len()).copied());
            base.resize(character_offset + prefix_dimensions.len(), 0);
            for index in first..last {
                base.push(index);
                self.set_checked(variable, base.clone(), value.clone(), span)?;
                base.pop();
            }
        }
        Ok(false)
    }

    pub(in crate::vm) fn resolve_dynamic_varset_target(
        &self,
        source: &str,
        target: VariableId,
        mut raw: Vec<i64>,
        span: Span,
    ) -> Result<(VariableId, Vec<i64>), VmEvent> {
        let variable = self.resolve_reference_checked(target, span)?;
        let Some(layout) = self.resolved_layout(variable) else {
            return Err(self.fault(
                "E_VARSETEX_VARIABLE",
                &format!("VARSETEX variable does not exist: {}", source.trim()),
                span,
            ));
        };
        if layout.constant || layout.forbidden || layout.computed != ComputedVariable::None {
            return Err(self.fault(
                "E_VARSETEX_VARIABLE",
                "VARSETEX requires a mutable concrete variable",
                span,
            ));
        }
        let mut indices = Vec::new();
        if layout.character {
            if raw.len() > layout.dimensions.len() + 1 {
                return Err(self.fault(
                    "E_VARSETEX_RANK",
                    "VARSETEX character variable has too many indices",
                    span,
                ));
            }
            let character = if raw.len() == layout.dimensions.len() + 1 {
                raw.remove(0)
            } else {
                self.target_slot()
            };
            if character < 0 || character >= i64::from(self.data.character_count) {
                return Err(self.fault(
                    "E_CHARACTER_RANGE",
                    "VARSETEX character index is out of range",
                    span,
                ));
            }
            indices.push(character);
        } else if raw.len() > layout.dimensions.len() {
            return Err(self.fault(
                "E_VARSETEX_RANK",
                "VARSETEX variable has too many indices",
                span,
            ));
        }
        if raw
            .iter()
            .zip(&layout.dimensions)
            .any(|(&index, &length)| index < 0 || index >= i64::from(length))
        {
            return Err(self.fault(
                "E_INDEX_RANGE",
                "VARSETEX variable index is out of range",
                span,
            ));
        }
        indices.extend(raw);
        Ok((variable, indices))
    }

    pub(in crate::vm) fn finish_dynamic_variable_expression(
        &mut self,
        machine: &mut ExpressionMachine,
        request: DynamicVariableRequest,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (variable, indices, value_type) = self.resolve_dynamic_variable_address(
            &request.source,
            request.target.variable,
            request.raw,
            span,
        )?;
        match request.operation {
            DynamicVariableOperation::GetInteger => {
                if value_type != ValueType::Integer {
                    return Err(self.fault(
                        "E_GETVAR_TYPE",
                        "GETVAR target must be an integer variable",
                        span,
                    ));
                }
                let value = self.get_checked(variable, &indices, span)?;
                machine
                    .push_value(value)
                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))
            }
            DynamicVariableOperation::GetString => {
                if value_type != ValueType::String {
                    return Err(self.fault(
                        "E_GETVARS_TYPE",
                        "GETVARS target must be a string variable",
                        span,
                    ));
                }
                let value = self.get_checked(variable, &indices, span)?;
                machine
                    .push_value(value)
                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))
            }
            DynamicVariableOperation::Set => {
                let value = request.value.ok_or_else(|| {
                    self.fault(
                        "E_EXPR_STATE",
                        "SETVAR expression is missing its value",
                        span,
                    )
                })?;
                machine.push(
                    value,
                    ExpressionSink::DynamicVariableSet {
                        variable,
                        indices,
                        value_type,
                    },
                );
                Ok(())
            }
        }
    }

    pub(in crate::vm) fn finish_dynamic_variable_set(
        &mut self,
        machine: &mut ExpressionMachine,
        source: &str,
        target: VariableId,
        raw: Vec<i64>,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let (variable, indices, value_type) =
            self.resolve_dynamic_variable_address(source, target, raw, span)?;
        if !matches!(
            (value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        ) {
            return Err(self.fault(
                "E_SETVAR_TYPE",
                "SETVAR value type does not match its target",
                span,
            ));
        }
        self.set_checked(variable, indices, value, span)?;
        machine
            .push_value(Value::Int(1))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }

    pub(in crate::vm) fn resolve_dynamic_variable_address(
        &self,
        source: &str,
        target: VariableId,
        raw: Vec<i64>,
        span: Span,
    ) -> Result<(VariableId, Vec<i64>, ValueType), VmEvent> {
        let variable = self.resolve_reference_checked(target, span)?;
        let Some(layout) = self.resolved_layout(variable).cloned() else {
            return Err(self.fault(
                "E_DYNAMIC_VARIABLE",
                &format!("dynamic variable does not exist: {}", source.trim()),
                span,
            ));
        };
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        let indices = if layout.character {
            match layout.dimensions.len() {
                0 if raw.is_empty() => vec![self.target_slot()],
                0 if raw.len() == 1 => raw,
                1 if raw.is_empty() => vec![self.target_slot(), 0],
                1 if raw.len() == 1 => vec![self.target_slot(), raw[0]],
                1 if raw.len() == 2 => raw,
                dimensions if raw.len() == dimensions + 1 => raw,
                _ => {
                    return Err(self.fault(
                        "E_DYNAMIC_VARIABLE_RANK",
                        "dynamic character variable has an invalid number of indices",
                        span,
                    ));
                }
            }
        } else {
            match layout.dimensions.len() {
                0 if raw.is_empty() => raw,
                1 if raw.is_empty() => vec![0],
                dimensions if raw.len() == dimensions => raw,
                _ => {
                    return Err(self.fault(
                        "E_DYNAMIC_VARIABLE_RANK",
                        "dynamic variable has an invalid number of indices",
                        span,
                    ));
                }
            }
        };
        let offset = usize::from(layout.character);
        if layout.character
            && indices
                .first()
                .is_none_or(|slot| *slot < 0 || *slot >= i64::from(self.data.character_count))
        {
            return Err(self.fault(
                "E_CHARACTER_RANGE",
                "dynamic variable character index is out of range",
                span,
            ));
        }
        if indices[offset..]
            .iter()
            .zip(&layout.dimensions)
            .any(|(&index, &length)| index < 0 || index >= i64::from(length))
        {
            return Err(self.fault(
                "E_INDEX_RANGE",
                "dynamic variable index is out of range",
                span,
            ));
        }
        Ok((variable, indices, layout.value_type))
    }

    pub(in crate::vm) fn dynamic_variable_target(
        &mut self,
        source: &str,
        span: Span,
    ) -> Result<Arc<VariableTarget>, VmEvent> {
        let source = source.trim();
        if let Some(target) = self
            .dynamic_targets
            .get(&self.current_function)
            .and_then(|targets| targets.get(source))
        {
            return Ok(target.clone());
        }
        if source.len() > MAX_DYNAMIC_SOURCE_BYTES {
            return Err(self.fault(
                "E_DYNAMIC_CACHE_LIMIT",
                "dynamic variable cache limit exceeded",
                span,
            ));
        }
        let base = source
            .split_once(':')
            .map_or(source, |(base, _)| base)
            .trim();
        let base_variable = self.resolve_variable(base).ok_or_else(|| {
            self.fault(
                "E_DYNAMIC_VARIABLE",
                &format!("dynamic variable does not exist: {base}"),
                span,
            )
        })?;
        let base_layout = self
            .program
            .variable_layouts
            .get(base_variable as usize)
            .ok_or_else(|| self.fault("E_VARIABLE_ID", "invalid variable id", span))?;
        let index_offset = usize::from(
            base_layout.character
                && base_layout.dimensions.len() == 1
                && outer_index_count(source) <= 1,
        );
        let aliases = self.dynamic_aliases();
        let functions = self.function_ids.clone();
        let index_names = self.dynamic_index_names.clone();
        let options = self.expression_binding_options();
        let program = self.program.clone();
        let layout_count = program.variable_layouts.len();
        let metadata = self.metadata.clone();
        let target = self
            .compile_dynamic_transaction(|variables, strings| {
                let target = ExprCompiler::compile_target_contextual_with_options(
                    source,
                    variables,
                    strings,
                    Some(&aliases),
                    Some(&functions),
                    Some(&index_names),
                    index_offset,
                    Some(&program.variable_layouts),
                    options,
                    span,
                )?;
                if target.variable as usize >= layout_count
                    || metadata.temporary_variables.contains(&target.variable)
                    || target.indices.iter().any(|index| {
                        references_internal_variables(index, &metadata.temporary_variables)
                    })
                {
                    return Err(brera_core::Diagnostic::error(
                        "E_DYNAMIC_VARIABLE",
                        format!("dynamic variable does not exist: {base}"),
                        span,
                    ));
                }
                Ok(target)
            })
            .map_err(|error| match error {
                DynamicCompileError::Syntax(diagnostic)
                    if diagnostic.code == "E_DYNAMIC_VARIABLE" =>
                {
                    self.fault(&diagnostic.code, &diagnostic.message, span)
                }
                DynamicCompileError::Syntax(diagnostic) => self.fault(
                    "E_DYNAMIC_VARIABLE_SYNTAX",
                    &format!(
                        "invalid dynamic variable expression: {}",
                        diagnostic.message
                    ),
                    span,
                ),
                DynamicCompileError::Limit => self.fault(
                    "E_DYNAMIC_CACHE_LIMIT",
                    "dynamic runtime string limit exceeded",
                    span,
                ),
            })?;
        let target = Arc::new(target);
        if self.dynamic_target_count == MAX_DYNAMIC_CACHE_ENTRIES {
            // The fingerprint only controls admission; target lookups use the full key.
            let mut hasher = DefaultHasher::new();
            self.current_function.hash(&mut hasher);
            source.hash(&mut hasher);
            let candidate = hasher.finish();
            if self.dynamic_target_candidates.is_empty() {
                self.dynamic_target_candidates
                    .resize(MAX_DYNAMIC_CACHE_ENTRIES, None);
            }
            let slot =
                &mut self.dynamic_target_candidates[candidate as usize % MAX_DYNAMIC_CACHE_ENTRIES];
            if *slot != Some(candidate) {
                *slot = Some(candidate);
                return Ok(target);
            }
            *slot = None;
            let (&function, targets) = self.dynamic_targets.iter_mut().next().unwrap();
            let key = targets.keys().next().unwrap().clone();
            targets.remove(&key);
            if targets.is_empty() {
                self.dynamic_targets.remove(&function);
            }
        } else {
            self.dynamic_target_count += 1;
        }
        self.dynamic_targets
            .entry(self.current_function)
            .or_default()
            .insert(source.to_owned(), target.clone());
        Ok(target)
    }

    pub(in crate::vm) fn compile_dynamic_expression(
        &mut self,
        source: &str,
        span: Span,
    ) -> Result<ExprCode, RuntimeFault> {
        let source = source.trim();
        let key = (self.current_function, source.to_owned());
        if let Some(expression) = self.dynamic_expressions.get(&key) {
            return Ok(expression.clone());
        }
        if source.len() > MAX_DYNAMIC_SOURCE_BYTES {
            return Err(self.runtime_fault(
                "E_DYNAMIC_CACHE_LIMIT",
                "dynamic expression cache limit exceeded",
                span,
            ));
        }
        let aliases = self.dynamic_aliases();
        let functions = self.function_ids.clone();
        let index_names = self.dynamic_index_names.clone();
        let mut options = self.expression_binding_options();
        options.escaped_utf16 = source.contains('\0');
        let metadata = self.metadata.clone();
        let program = self.program.clone();
        let expression = self
            .compile_dynamic_transaction(|variables, strings| {
                let expression = ExprCompiler::compile_named_with_options(
                    source,
                    variables,
                    strings,
                    Some(&aliases),
                    Some(&functions),
                    Some(&index_names),
                    Some(&program.variable_layouts),
                    options,
                    span,
                )?;
                if references_internal_variables(&expression, &metadata.temporary_variables) {
                    return Err(brera_core::Diagnostic::error(
                        "E_DYNAMIC_VARIABLE",
                        "expression references an internal variable",
                        span,
                    ));
                }
                if brera_core::has_invalid_expression_type(&program, &expression, span, false) {
                    return Err(brera_core::Diagnostic::error(
                        "E_VERIFY_EXPRESSION_TYPE",
                        INVALID_DYNAMIC_EXPRESSION,
                        span,
                    ));
                }
                Ok(expression)
            })
            .map_err(|error| match error {
                DynamicCompileError::Syntax(diagnostic) => self.runtime_fault(
                    "E_RETURNFORM_SYNTAX",
                    &format!("invalid RETURNFORM expression: {}", diagnostic.message),
                    span,
                ),
                DynamicCompileError::Limit => self.runtime_fault(
                    "E_DYNAMIC_CACHE_LIMIT",
                    "dynamic runtime string limit exceeded",
                    span,
                ),
            })?;
        if self.dynamic_expressions.len() >= MAX_DYNAMIC_CACHE_ENTRIES
            && let Some(evicted) = self.dynamic_expressions.keys().next().cloned()
        {
            self.dynamic_expressions.remove(&evicted);
        }
        self.dynamic_expressions.insert(key, expression.clone());
        Ok(expression)
    }

    pub(in crate::vm) fn compile_dynamic_integer_expression(
        &mut self,
        source: &str,
        span: Span,
    ) -> Result<ExprCode, RuntimeFault> {
        let expression = self.compile_dynamic_expression(source, span)?;
        if brera_core::infer_expression_type(&self.program, &expression)
            != Some(brera_core::ValueType::Integer)
        {
            return Err(self.runtime_fault(
                "E_RETURNFORM_SYNTAX",
                "invalid RETURNFORM expression: expected integer expression",
                span,
            ));
        }
        Ok(expression)
    }

    pub(in crate::vm) fn compile_dynamic_form(
        &mut self,
        source: &str,
        span: Span,
    ) -> Result<ExprCode, RuntimeFault> {
        let key = (self.current_function, source.to_owned());
        if let Some(form) = self.dynamic_forms.get(&key) {
            return Ok(form.clone());
        }
        if source.len() > MAX_DYNAMIC_SOURCE_BYTES {
            return Err(self.runtime_fault(
                "E_DYNAMIC_CACHE_LIMIT",
                "dynamic form cache limit exceeded",
                span,
            ));
        }
        let aliases = self.dynamic_aliases();
        let functions = self.function_ids.clone();
        let index_names = self.dynamic_index_names.clone();
        let mut options = self.expression_binding_options();
        options.escaped_utf16 = source.contains('\0');
        let metadata = self.metadata.clone();
        let program = self.program.clone();
        let triple_symbols = !self
            .program
            .project_config
            .runtime_flag("SystemIgnoreTripleSymbol");
        let form = self
            .compile_dynamic_transaction(|variables, strings| {
                let expression = FormCompiler::compile_named_with_form_options(
                    source,
                    variables,
                    strings,
                    Some(&aliases),
                    Some(&functions),
                    Some(&index_names),
                    Some(&program.variable_layouts),
                    options,
                    triple_symbols,
                    span,
                )?;
                if references_internal_variables(&expression, &metadata.temporary_variables) {
                    return Err(brera_core::Diagnostic::error(
                        "E_DYNAMIC_VARIABLE",
                        "expression references an internal variable",
                        span,
                    ));
                }
                if brera_core::has_invalid_expression_type(&program, &expression, span, false) {
                    return Err(brera_core::Diagnostic::error(
                        "E_VERIFY_EXPRESSION_TYPE",
                        INVALID_DYNAMIC_EXPRESSION,
                        span,
                    ));
                }
                Ok(expression)
            })
            .map_err(|error| match error {
                DynamicCompileError::Syntax(diagnostic) => self.runtime_fault(
                    "E_STRFORM_SYNTAX",
                    &format!("invalid STRFORM string: {}", diagnostic.message),
                    span,
                ),
                DynamicCompileError::Limit => self.runtime_fault(
                    "E_DYNAMIC_CACHE_LIMIT",
                    "dynamic runtime string limit exceeded",
                    span,
                ),
            })?;
        if self.dynamic_forms.len() >= MAX_DYNAMIC_CACHE_ENTRIES
            && let Some(evicted) = self.dynamic_forms.keys().next().cloned()
        {
            self.dynamic_forms.remove(&evicted);
        }
        self.dynamic_forms.insert(key, form.clone());
        Ok(form)
    }

    pub(in crate::vm) fn expression_binding_options(&self) -> brera_core::ExprBindingOptions {
        let config = &self.program.project_config;
        let ignore_case = config.runtime_flag("IgnoreCase");
        brera_core::ExprBindingOptions {
            ignore_case,
            function_ignore_case: config.function_names_ignore_case(),
            allow_full_space: config.runtime_flag("SystemAllowFullSpace"),
            expand_triple_symbols: !config.runtime_flag("SystemIgnoreTripleSymbol"),
            system_no_target: config.runtime_flag("SystemNoTarget"),
            compat_rand: config.runtime_flag("CompatiRAND"),
            translations_enabled: self.program.translations.has_name_tables(),
            escaped_utf16: false,
        }
    }

    pub(in crate::vm) fn compile_dynamic_transaction<T>(
        &mut self,
        compile: impl FnOnce(&mut Interner, &mut Interner) -> Result<T, brera_core::Diagnostic>,
    ) -> Result<T, DynamicCompileError> {
        let base_strings = self.program.strings.len();
        let mut variables = self.dynamic_variables.transaction();
        let mut strings = self.dynamic_strings.transaction();
        let value = compile(&mut variables, &mut strings).map_err(DynamicCompileError::Syntax)?;
        if strings
            .len()
            .checked_sub(base_strings)
            .is_none_or(|count| count > MAX_DYNAMIC_RUNTIME_STRINGS)
        {
            return Err(DynamicCompileError::Limit);
        }
        variables.commit();
        strings.commit();

        Ok(value)
    }

    pub(in crate::vm) fn dynamic_aliases(&self) -> NameMap<String, VariableId> {
        self.current_function
            .and_then(|function| self.program.function(function))
            .map(|function| {
                function
                    .local_names
                    .iter()
                    .map(|name| self.program.project_config.variable_name_key(name))
                    .zip(function.local_variables.iter().copied())
                    .filter(|(name, variable)| {
                        self.global_argument_override(*variable, name).is_none()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::vm) fn global_argument_override(
        &self,
        variable: VariableId,
        name: &str,
    ) -> Option<VariableId> {
        let (kind, _) = self
            .program
            .variables
            .get(variable as usize)?
            .split_once('@')?;
        if kind != name || !matches!(kind, "ARG" | "ARGS") {
            return None;
        }
        let global = *self.variable_ids.get(kind)?;
        self.program.variable_layouts[global as usize]
            .global
            .then_some(global)
    }

    fn qualified_local_variable(&self, name: &str) -> Option<VariableId> {
        let (kind, owner) = name.trim().split_once('@')?;
        if owner.is_empty() || owner.contains('@') {
            return None;
        }
        let kind = self.program.project_config.variable_name_key(kind);
        if !matches!(kind.as_str(), "LOCAL" | "LOCALS" | "ARG" | "ARGS") {
            return None;
        }
        let owner = self.program.project_config.function_name_key(owner);
        self.variable_ids.get(&format!("{kind}@{owner}")).copied()
    }

    pub(in crate::vm) fn dynamic_function_id(&mut self, raw: &str) -> Option<u32> {
        if let Some(function) = self.dynamic_function_ids.get(raw) {
            return *function;
        }
        let key = self
            .program
            .project_config
            .function_name_key_preserving_whitespace(raw);
        let function = self.function_ids.get(&key).copied();
        if raw.len() <= MAX_DYNAMIC_FUNCTION_KEY_BYTES {
            let cache_key = raw.to_owned();
            let entry_bytes = cache_key
                .capacity()
                .saturating_add(std::mem::size_of::<Option<u32>>());
            if self.dynamic_function_ids.len() >= MAX_DYNAMIC_CACHE_ENTRIES
                || self
                    .dynamic_function_cache_bytes
                    .saturating_add(entry_bytes)
                    > MAX_DYNAMIC_FUNCTION_CACHE_BYTES
            {
                self.dynamic_function_ids.clear();
                self.dynamic_function_cache_bytes = 0;
            }
            self.dynamic_function_ids.insert(cache_key, function);
            self.dynamic_function_cache_bytes = self
                .dynamic_function_cache_bytes
                .saturating_add(entry_bytes);
        }
        function
    }

    pub(in crate::vm) fn skipped_function(&self, raw: &str) -> bool {
        let name = self
            .program
            .project_config
            .function_name_key_preserving_whitespace(raw);
        self.program.skipped_functions.iter().any(|function| {
            self.program
                .project_config
                .function_name_key_preserving_whitespace(if function.source_name.is_empty() {
                    &function.name
                } else {
                    &function.source_name
                })
                == name
        })
    }

    pub(in crate::vm) fn set_current_function(&mut self, function: Option<u32>) {
        #[cfg(feature = "vm-profile")]
        self.profile.switch(&self.call_stack, function);
        self.current_function = function;
        if let Some(function) = function
            && let Some(executed) = self.executed_functions.get_mut(function as usize)
            && !*executed
        {
            *executed = true;
        }
    }

    pub(in crate::vm) fn record_builtin(&mut self, builtin: u32) {
        if let Some(executed) = self.executed_builtins.get_mut(builtin as usize)
            && !*executed
        {
            *executed = true;
        }
    }

    pub(in crate::vm) fn target_slot(&self) -> i64 {
        self.current_function
            .and_then(|id| self.metadata.target_variables.get(id as usize))
            .copied()
            .unwrap_or(self.metadata.global_target)
            .map(|target| self.get(target, &[]).as_int())
            .unwrap_or(0)
    }

    pub(in crate::vm) fn resolve_variable(&self, name: &str) -> Option<VariableId> {
        if name.contains('\0') {
            return None;
        }
        let name = name.trim();
        if let Some(variable) = self.qualified_local_variable(name) {
            return (!self.metadata.temporary_variables.contains(&variable)).then_some(variable);
        }
        let ignore_case = self.program.project_config.runtime_flag("IgnoreCase");
        let key = self.program.project_config.variable_name_key(name);
        self.current_function
            .and_then(|id| self.program.function(id))
            .and_then(|function| {
                function
                    .local_names
                    .iter()
                    .zip(function.local_variables.iter().copied())
                    .rev()
                    .find_map(|(local, variable)| {
                        ((local == &key
                            || (ignore_case
                                && self.program.project_config.variable_name_key(local) == key))
                            && self.global_argument_override(variable, &key).is_none())
                        .then_some(variable)
                    })
            })
            .or_else(|| {
                (!key.starts_with("__BRERA_LOCAL_"))
                    .then(|| self.variable_ids.get(&key).copied())
                    .flatten()
            })
            .filter(|variable| !self.metadata.temporary_variables.contains(variable))
    }

    pub(in crate::vm) fn resolve_variable_name(&self, name: &str) -> Option<VariableId> {
        (name.trim() == name)
            .then(|| self.resolve_variable(name))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use brera_core::{CompatibilityProfile, ProgramBundle, ProgramSource, compile_bundle};

    use super::*;

    fn make_vm() -> Vm {
        Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "cache.erb".into(),
                    text: "@SYSTEM_TITLE\nRETURN\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile fixture"),
        )
    }

    #[test]
    fn dynamic_call_name_borrows_utf8_and_validates_utf16() {
        let utf8 = Value::String("NAME_123");
        assert!(matches!(
            dynamic_call_name(&utf8),
            Some(Cow::Borrowed("NAME_123"))
        ));
        assert_eq!(
            dynamic_call_name(&Value::Text(EraString::Utf16(vec![0x0041, 0xd55c]))).as_deref(),
            Some("A한")
        );
        assert!(dynamic_call_name(&Value::Text(EraString::Utf16(vec![0xd800]))).is_none());
        assert_eq!(dynamic_call_name(&Value::Int(-42)).as_deref(), Some("-42"));
        assert_eq!(dynamic_call_name(&Value::Empty).as_deref(), Some(""));
    }

    #[test]
    fn dynamic_function_cache_is_bounded() {
        let mut vm = make_vm();
        for index in 0..=MAX_DYNAMIC_CACHE_ENTRIES {
            vm.dynamic_function_id(&format!("MISSING_{index}"));
        }
        assert!(vm.dynamic_function_ids.len() <= MAX_DYNAMIC_CACHE_ENTRIES);

        let long_key = "X".repeat(MAX_DYNAMIC_FUNCTION_KEY_BYTES + 1);
        let bytes = vm.dynamic_function_cache_bytes;
        vm.dynamic_function_id(&long_key);
        assert!(!vm.dynamic_function_ids.contains_key(&long_key));
        assert_eq!(vm.dynamic_function_cache_bytes, bytes);
        assert!(vm.dynamic_function_ids.len() <= MAX_DYNAMIC_CACHE_ENTRIES);

        let mut vm = make_vm();
        let prefix = "Y".repeat(1_024);
        for index in 0..=MAX_DYNAMIC_FUNCTION_CACHE_BYTES / 1_028 {
            vm.dynamic_function_id(&format!("{prefix}{index}"));
        }
        assert!(vm.dynamic_function_cache_bytes <= MAX_DYNAMIC_FUNCTION_CACHE_BYTES);
    }

    #[test]
    fn dynamic_compilation_rolls_back_both_interners_on_error() {
        let mut vm = make_vm();
        let variables = vm.dynamic_variables.len();
        let strings = vm.dynamic_strings.len();
        let error = vm.compile_dynamic_transaction::<()>(|variables, strings| {
            variables.intern("temporary-variable");
            strings.intern("temporary-string");
            Err(brera_core::Diagnostic::error(
                "E_TEST",
                "invalid",
                Span::default(),
            ))
        });
        assert!(matches!(error, Err(DynamicCompileError::Syntax(_))));
        assert_eq!(vm.dynamic_variables.len(), variables);
        assert_eq!(vm.dynamic_strings.len(), strings);
        assert_eq!(vm.dynamic_variables.id("temporary-variable"), None);
        assert_eq!(vm.dynamic_strings.id("temporary-string"), None);

        let base = vm.program.strings.len();
        let mut index = 0;
        while vm.dynamic_strings.len() - base < MAX_DYNAMIC_RUNTIME_STRINGS {
            vm.dynamic_strings.intern(format!("limit-value-{index}"));
            index += 1;
        }
        let error = vm.compile_dynamic_transaction(|variables, strings| {
            variables.intern("limit-variable");
            strings.intern("limit-string");
            Ok(())
        });
        assert!(matches!(error, Err(DynamicCompileError::Limit)));
        assert_eq!(vm.dynamic_variables.id("limit-variable"), None);
        assert_eq!(vm.dynamic_strings.id("limit-string"), None);
        assert_eq!(vm.dynamic_strings.len() - base, MAX_DYNAMIC_RUNTIME_STRINGS);
    }
}
