use super::*;

const MAX_REGEX_CACHE_ENTRIES: usize = 4_096;
const MAX_REGEX_PATTERN_BYTES: usize = 64 * 1024;

impl Vm {
    pub(super) fn prepare_regex_match(
        &mut self,
        source: &brera_core::EraString,
        pattern: &brera_core::EraString,
        output: bool,
        group_count: Option<VariableTarget>,
        matches: Option<VariableTarget>,
        span: Span,
    ) -> Result<RegexMatchResult, VmEvent> {
        let source_text = brera_core::encode_regex_text(source);
        let expression = self.cached_regex_era("REGEXPMATCH", pattern, "E_BUILTIN_REGEX", span)?;
        let explicit_output = group_count.is_some() && matches.is_some();
        let group_length = expression.captures_len();
        let (count, values) = if output || explicit_output {
            let capacity = self.regex_output_capacity(output, matches.as_ref(), span)?;
            let mut count = 0_i64;
            let mut values = Vec::with_capacity(capacity.min(group_length));
            for captures in expression.captures_iter(&source_text) {
                let captures = captures
                    .map_err(|error| self.regex_runtime_fault("REGEXPMATCH", error, span))?;
                count = count.checked_add(1).ok_or_else(|| {
                    self.fault(
                        "E_REGEX_MATCH_LIMIT",
                        "REGEXPMATCH match count overflowed",
                        span,
                    )
                })?;
                for index in 0..group_length {
                    if values.len() == capacity {
                        break;
                    }
                    values.push(
                        captures
                            .get_by_ordinal(index)
                            .map_or_else(brera_core::EraString::new, |capture| {
                                brera_core::decode_regex_text(capture.as_str())
                            }),
                    );
                }
            }
            (count, values)
        } else {
            let count = expression
                .find_iter(&source_text)
                .try_fold(0_i64, |count, found| {
                    found.map_err(|error| self.regex_runtime_fault("REGEXPMATCH", error, span))?;
                    count.checked_add(1).ok_or_else(|| {
                        self.fault(
                            "E_REGEX_MATCH_LIMIT",
                            "REGEXPMATCH match count overflowed",
                            span,
                        )
                    })
                })?;
            (count, Vec::new())
        };

        if output {
            if let Some(result) = self.resolve_variable("RESULT") {
                self.set_internal(result, vec![1], Value::Int(group_length as i64));
            }
            self.write_regex_matches("RESULTS", &values, span)?;
        }
        Ok(RegexMatchResult {
            count,
            group_length: group_length as i64,
            values,
            group_count,
            matches,
        })
    }

    #[cfg(test)]
    pub(super) fn cached_regex(
        &mut self,
        name: &str,
        pattern: &str,
        code: &str,
        span: Span,
    ) -> Result<brera_core::CompiledRegex, VmEvent> {
        self.cached_regex_era(name, &pattern.into(), code, span)
    }

    pub(super) fn cached_regex_era(
        &mut self,
        name: &str,
        pattern: &brera_core::EraString,
        code: &str,
        span: Span,
    ) -> Result<brera_core::CompiledRegex, VmEvent> {
        let key = brera_core::encode_regex_text(pattern);
        if let Some(expression) = self.regex_cache.get(&key) {
            return Ok(expression.clone());
        }
        if key.len() > MAX_REGEX_PATTERN_BYTES {
            return Err(self.fault(
                "E_BUILTIN_REGEX_LIMIT",
                "regular expression cache limit exceeded",
                span,
            ));
        }
        let expression = brera_core::compile_regex_utf16(pattern).map_err(|error| match error {
            ReplaceError::Regex(error) | ReplaceError::RegexRuntime(error) => self.fault(
                code,
                &format!("{name} received an invalid regular expression: {error}"),
                span,
            ),
            ReplaceError::InvalidPattern(message) => self.fault(code, &message, span),
            ReplaceError::OutputTooLarge => self.fault(
                "E_STRING_RESULT_LIMIT",
                "regular expression exceeds the runtime limit",
                span,
            ),
        })?;
        if self.regex_cache.len() >= MAX_REGEX_CACHE_ENTRIES
            && let Some(evicted) = self.regex_cache.keys().next().cloned()
        {
            self.regex_cache.remove(&evicted);
        }
        self.regex_cache.insert(key.clone(), expression);
        Ok(self.regex_cache.get(&key).expect("cached regex").clone())
    }

    fn regex_output_capacity(
        &self,
        output: bool,
        matches: Option<&VariableTarget>,
        span: Span,
    ) -> Result<usize, VmEvent> {
        let mut capacity = 0;
        if output {
            let variable = self
                .resolve_variable("RESULTS")
                .ok_or_else(|| self.fault("E_VARIABLE_ID", "RESULTS is not defined", span))?;
            capacity = self.regex_target_capacity(variable, span)?;
        }
        if let Some(matches) = matches {
            capacity = capacity.max(self.regex_target_capacity(matches.variable, span)?);
        }
        Ok(capacity)
    }

    fn regex_target_capacity(&self, variable: VariableId, span: Span) -> Result<usize, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout = self.resolved_layout(variable).ok_or_else(|| {
            self.fault("E_VARIABLE_ID", "invalid REGEXPMATCH output variable", span)
        })?;
        if layout.value_type != ValueType::String
            || layout.character
            || layout.constant
            || layout.dimensions.len() != 1
        {
            return Err(self.fault(
                "E_REGEX_OUTPUT",
                "REGEXPMATCH output must be a mutable one-dimensional string array",
                span,
            ));
        }
        Ok(layout.dimensions[0] as usize)
    }

    pub(super) fn regex_replace(
        &mut self,
        source: &brera_core::EraString,
        pattern: &brera_core::EraString,
        replacement: &brera_core::EraString,
        span: Span,
    ) -> Result<brera_core::EraString, VmEvent> {
        let expression = self.cached_regex_era("REPLACE", pattern, "E_BUILTIN_REGEX", span)?;
        replace_regex_dotnet(
            &expression,
            &brera_core::encode_regex_text(source),
            &brera_core::encode_regex_text(replacement),
        )
        .map(|value| brera_core::decode_regex_text(&value))
        .map_err(|error| match error {
            ReplaceError::Regex(error) | ReplaceError::RegexRuntime(error) => {
                self.regex_runtime_fault("REPLACE", error, span)
            }
            ReplaceError::OutputTooLarge => self.fault(
                "E_STRING_RESULT_LIMIT",
                "REPLACE result exceeds the runtime limit",
                span,
            ),
            ReplaceError::InvalidPattern(error) => self.fault(
                "E_BUILTIN_REGEX",
                &format!("REPLACE received an invalid regular expression: {error}"),
                span,
            ),
        })
    }

    pub(super) fn replace_from_array(
        &mut self,
        source: &brera_core::EraString,
        pattern: &brera_core::EraString,
        replacement: Option<VariableId>,
        span: Span,
    ) -> Result<brera_core::EraString, VmEvent> {
        let variable = replacement.ok_or_else(|| {
            self.fault(
                "E_REPLACE_ARRAY",
                "REPLACE mode 1 requires a one-dimensional string array variable",
                span,
            )
        })?;
        let variable = self.resolve_reference_checked(variable, span)?;
        let layout = self
            .resolved_layout(variable)
            .ok_or_else(|| self.fault("E_VARIABLE_ID", "invalid variable id", span))?;
        if layout.forbidden {
            return Err(self.fault(
                "E_FORBIDDEN_VARIABLE",
                "variable is prohibited by VariableSize.csv",
                span,
            ));
        }
        if layout.value_type != ValueType::String
            || layout.dimensions.len() != 1
            || layout.character
            || layout.constant
            || layout.computed != ComputedVariable::None
        {
            return Err(self.fault(
                "E_REPLACE_ARRAY",
                "REPLACE mode 1 requires a one-dimensional string array variable",
                span,
            ));
        }
        let length = layout.dimensions[0] as usize;
        let source_text = brera_core::encode_regex_text(source);
        let expression = self.cached_regex_era("REPLACE", pattern, "E_BUILTIN_REGEX", span)?;
        let mut index = 0;
        expression
            .try_replacen(&source_text, 0, |_| {
                let value = if index < length {
                    self.get(variable, &[index as i64]).as_era_string()
                } else {
                    brera_core::EraString::new()
                };
                index += 1;
                brera_core::encode_regex_text(&value)
            })
            .map(|value| brera_core::decode_regex_text(&value))
            .map_err(|error| match error {
                ReplaceError::Regex(error) | ReplaceError::RegexRuntime(error) => {
                    self.regex_runtime_fault("REPLACE", error, span)
                }
                ReplaceError::OutputTooLarge => self.fault(
                    "E_STRING_RESULT_LIMIT",
                    "REPLACE result exceeds the runtime limit",
                    span,
                ),
                ReplaceError::InvalidPattern(error) => self.fault("E_BUILTIN_REGEX", &error, span),
            })
    }

    pub(super) fn regex_runtime_fault(
        &self,
        name: &str,
        error: fancy_regex::Error,
        span: Span,
    ) -> VmEvent {
        self.fault(
            "E_BUILTIN_REGEX_RUNTIME",
            &format!("{name} regular expression failed while matching: {error}"),
            span,
        )
    }

    pub(super) fn continue_regex_match_outputs(
        &mut self,
        machine: &mut ExpressionMachine,
        result: RegexMatchResult,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(target) = result.group_count.clone() else {
            machine
                .push_value(Value::Int(result.count))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
            return Ok(());
        };
        if let Some(index) = target.indices.first().cloned() {
            machine.push(
                index,
                ExpressionSink::RegexMatchGroupIndex {
                    result,
                    target,
                    next: 1,
                    values: Vec::new(),
                },
            );
        } else {
            let count = self.finish_regex_match_outputs(result, Vec::new(), span)?;
            machine
                .push_value(Value::Int(count))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
        }
        Ok(())
    }

    pub(super) fn finish_regex_match_outputs(
        &mut self,
        result: RegexMatchResult,
        group_indices: Vec<i64>,
        span: Span,
    ) -> Result<i64, VmEvent> {
        if let (Some(group_count), Some(matches)) = (result.group_count, result.matches) {
            let variable = self.resolve_reference_checked(group_count.variable, span)?;
            self.set_internal(variable, group_indices, Value::Int(result.group_length));
            let target = self.resolve_mutable_array_slice_values(
                matches.variable,
                Vec::new(),
                "REGEXPMATCH",
                span,
            )?;
            for (index, value) in result.values.iter().take(target.length).enumerate() {
                let mut indices = target.prefix.clone();
                indices.push(index as i64);
                self.set_internal(target.variable, indices, Value::String(value.clone()));
            }
        }
        Ok(result.count)
    }

    fn write_regex_matches(
        &mut self,
        variable_name: &str,
        values: &[brera_core::EraString],
        span: Span,
    ) -> Result<(), VmEvent> {
        let variable = self.resolve_variable(variable_name).ok_or_else(|| {
            self.fault(
                "E_VARIABLE_ID",
                &format!("{variable_name} is not defined"),
                span,
            )
        })?;
        let target =
            self.resolve_mutable_array_slice_values(variable, Vec::new(), "REGEXPMATCH", span)?;
        for (index, value) in values.iter().take(target.length).enumerate() {
            let mut indices = target.prefix.clone();
            indices.push(index as i64);
            self.set_internal(target.variable, indices, Value::String(value.clone()));
        }
        Ok(())
    }
}
