use super::data_table_builtin::DataTableCellSetPreflight;
use super::xml_builtin::{strict_xml_text, xml_operand_may_mutate};
use super::*;

#[path = "expression_eval_mutation.rs"]
mod mutation;

impl Vm {
    pub(super) fn simple_indices(&self, codes: &[ExprCode]) -> Option<SmallVec<[i64; 4]>> {
        let mut indices = SmallVec::new();
        for code in codes {
            let index = match code.as_slice() {
                [ExprOp::Int(n), op, ExprOp::Binary(BinaryOp::Add)]
                | [op, ExprOp::Int(n), ExprOp::Binary(BinaryOp::Add)] => {
                    self.integer_operand(op)?.wrapping_add(*n)
                }
                [op] => self.integer_operand(op)?,
                _ => self
                    .read_integer_expression_inner(code, Span::default(), false)?
                    .ok()?,
            };
            indices.push(index);
        }
        Some(indices)
    }

    fn plain_operand(&self, op: &ExprOp) -> Option<&Value> {
        match op {
            ExprOp::Load(variable) => self.plain_value_at(*variable, &[]),
            ExprOp::LoadIndexed(expression) => {
                let indices = self.simple_indices(&expression.indices)?;
                self.plain_value_at(expression.variable, &indices)
            }
            _ => None,
        }
    }

    fn integer_operand(&self, op: &ExprOp) -> Option<i64> {
        if let ExprOp::Int(value) = op {
            return Some(*value);
        }
        match self.plain_operand(op)? {
            Value::Int(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn single_value(&self, code: &ExprCode) -> Option<Value> {
        let [op] = code.as_slice() else { return None };
        match op {
            ExprOp::Int(value) => Some(Value::Int(*value)),
            ExprOp::String(id) => Some(Value::string(self.dynamic_strings.get(*id)?)),
            _ => match self.plain_operand(op)? {
                Value::Text(_) if self.program.translations.has_name_tables() => None,
                Value::Empty => None,
                value => Some(value.clone()),
            },
        }
    }

    pub(super) fn single_integer(&self, code: &ExprCode) -> Option<i64> {
        let [op] = code.as_slice() else { return None };
        self.integer_operand(op)
    }

    pub(super) fn plain_argument(&self, code: &ExprCode, span: Span) -> Option<Value> {
        self.single_value(code).or_else(|| {
            self.read_integer_expression_inner(code, span, false)?
                .ok()
                .map(Value::Int)
        })
    }

    pub(super) fn eval_simple_integer_expression(
        &mut self,
        code: &ExprCode,
        span: Span,
    ) -> Option<Result<i64, VmEvent>> {
        let (call, negate) = match code.as_slice() {
            [ExprOp::ArrayFind(input)] if matches!(input.value.as_slice(), [ExprOp::Builtin(b)] if b.builtin == builtin_id::ESCAPE) =>
            {
                let request = self.array_find_request((**input).clone(), span).ok()?;
                return self.simple_escaped_array_find(&request, span);
            }
            [ExprOp::Builtin(call)] => (call, false),
            [ExprOp::Builtin(call), ExprOp::Unary(UnaryOp::Not)] => (call, true),
            _ => return self.read_integer_expression(code, span),
        };
        match call.builtin {
            builtin_id::MAX
            | builtin_id::MIN
            | builtin_id::LIMIT
            | builtin_id::INRANGE
            | builtin_id::GETBIT
            | builtin_id::ABS
            | builtin_id::SIGN
            | builtin_id::ISNUMERIC
            | builtin_id::TOINT => {}
            builtin_id::STRLENS | builtin_id::STRLENSU if self.program.translations.is_empty() => {}
            _ => return None,
        }
        let mut args = SmallVec::<[Value; 3]>::new();
        for argument in &call.arguments {
            args.push(if argument.len() == 1 {
                self.single_value(argument)?
            } else {
                Value::Int(self.read_integer_expression(argument, span)?.ok()?)
            });
        }
        Some(self.eval_builtin(call.builtin, &args, span).map(|v| {
            if negate {
                i64::from(!v.truthy())
            } else {
                v.as_int()
            }
        }))
    }

    // Only read plain operands. An unsupported operation can restart on the expression machine.
    fn read_integer_expression(&self, code: &ExprCode, span: Span) -> Option<Result<i64, VmEvent>> {
        self.read_integer_expression_inner(code, span, true)
    }

    fn read_integer_expression_inner(
        &self,
        code: &ExprCode,
        span: Span,
        allow_text: bool,
    ) -> Option<Result<i64, VmEvent>> {
        match code.as_slice() {
            [op] => return self.integer_operand(op).map(Ok),
            [
                left,
                ExprOp::String(id),
                ExprOp::Binary(op @ (BinaryOp::Equal | BinaryOp::NotEqual)),
            ] if allow_text && !self.program.translations.has_name_tables() => {
                let Value::Text(value) = self.plain_operand(left)? else {
                    return None;
                };
                let equal = value.as_str()? == self.dynamic_strings.get(*id)?;
                return Some(Ok(i64::from(equal == (*op == BinaryOp::Equal))));
            }
            [left, right, ExprOp::Binary(operation)] => {
                return Some(self.binary_integer(
                    *operation,
                    self.integer_operand(left)?,
                    self.integer_operand(right)?,
                    span,
                ));
            }
            _ => {}
        }
        let mut stack = SmallVec::<[i64; 4]>::new();
        for op in code {
            let value = match op {
                ExprOp::Int(_) | ExprOp::Load(_) | ExprOp::LoadIndexed(_) => {
                    self.integer_operand(op)?
                }
                ExprOp::Unary(operation) => {
                    let value = stack.pop()?;
                    match operation {
                        UnaryOp::Pos => value,
                        UnaryOp::Neg => value.wrapping_neg(),
                        UnaryOp::Not => i64::from(value == 0),
                        UnaryOp::BitNot => !value,
                    }
                }
                ExprOp::Binary(operation) => {
                    let right = stack.pop()?;
                    let left = stack.pop()?;
                    match self.binary_integer(*operation, left, right, span) {
                        Ok(value) => value,
                        Err(event) => return Some(Err(event)),
                    }
                }
                ExprOp::LogicalAnd(right) | ExprOp::LogicalOr(right) => {
                    let left = stack.pop()? != 0;
                    if left == matches!(op, ExprOp::LogicalOr(_)) {
                        i64::from(left)
                    } else {
                        match self.read_integer_expression_inner(right, span, allow_text)? {
                            Ok(value) => i64::from(value != 0),
                            Err(event) => return Some(Err(event)),
                        }
                    }
                }
                ExprOp::BinaryRightFirst(expression)
                    if matches!(expression.operation, BinaryOp::Div | BinaryOp::Rem) =>
                {
                    let right = stack.pop()?;
                    if right == 0 {
                        return Some(self.binary_integer(expression.operation, 0, right, span));
                    }
                    let left =
                        self.read_integer_expression_inner(&expression.left, span, allow_text)?;
                    match left
                        .and_then(|v| self.binary_integer(expression.operation, v, right, span))
                    {
                        Ok(value) => value,
                        Err(event) => return Some(Err(event)),
                    }
                }
                _ => return None,
            };
            stack.push(value);
        }
        if stack.len() != 1 {
            return None;
        }
        stack.pop().map(Ok)
    }

    pub(super) fn eval_simple_expression(
        &mut self,
        code: &ExprCode,
        span: Span,
    ) -> Option<Result<Value, VmEvent>> {
        if self.program.translations.has_name_tables()
            && code.iter().any(|op| {
                matches!(op, ExprOp::Load(variable) if self.translation_table_for_variable(*variable).is_some())
            })
        {
            return None;
        }
        if !code.iter().all(|op| {
            matches!(
                op,
                ExprOp::Int(_)
                    | ExprOp::String(_)
                    | ExprOp::Load(_)
                    | ExprOp::Unary(_)
                    | ExprOp::Binary(_)
            )
        }) {
            return None;
        }
        let mut stack = SmallVec::<[Value; 4]>::new();
        for op in code {
            let value = match op {
                ExprOp::Int(value) => Value::Int(*value),
                ExprOp::String(id) => {
                    Value::String(self.dynamic_strings.get(*id).unwrap_or_default().to_owned())
                }
                ExprOp::Load(variable) => match self.get_checked(*variable, &[], span) {
                    Ok(value) => value,
                    Err(event) => return Some(Err(event)),
                },
                ExprOp::Unary(operation) => {
                    let Some(value) = stack.pop() else {
                        return Some(Err(self.fault(
                            "E_EXPR_STACK",
                            "missing unary operand",
                            span,
                        )));
                    };
                    match operation {
                        UnaryOp::Pos => Value::Int(value.as_int()),
                        UnaryOp::Neg => Value::Int(value.as_int().wrapping_neg()),
                        UnaryOp::Not => Value::Int(i64::from(!value.truthy())),
                        UnaryOp::BitNot => Value::Int(!value.as_int()),
                    }
                }
                ExprOp::Binary(operation) => {
                    let Some(right) = stack.pop() else {
                        return Some(Err(self.fault(
                            "E_EXPR_STACK",
                            "missing right operand",
                            span,
                        )));
                    };
                    let Some(left) = stack.pop() else {
                        return Some(Err(self.fault(
                            "E_EXPR_STACK",
                            "missing left operand",
                            span,
                        )));
                    };
                    match self.binary(*operation, left, right, span) {
                        Ok(value) => value,
                        Err(event) => return Some(Err(event)),
                    }
                }
                _ => unreachable!("simple expression was prevalidated"),
            };
            stack.push(value);
        }
        Some(if stack.len() == 1 {
            Ok(stack.pop().unwrap_or_default())
        } else {
            Err(self.fault("E_EXPR_RESULT", "invalid expression result", span))
        })
    }

    pub(super) fn prepare_expression_call(
        &mut self,
        machine: &mut ExpressionMachine,
        call: &FunctionExpr,
        span: Span,
    ) -> Result<Option<ExpressionProgress>, VmEvent> {
        let function = call.function;
        self.validate_expression_call_target(function, span)?;
        let (values, mut jobs) =
            self.prepare_scheduled_arguments(function, &call.arguments, span)?;
        if let Some(code) = jobs.first_mut().and_then(|job| job.code.take()) {
            machine.push(
                code,
                ExpressionSink::FunctionArgument {
                    function,
                    jobs,
                    next: 1,
                    values,
                },
            );
            Ok(None)
        } else {
            Ok(Some(ExpressionProgress::Call { function, values }))
        }
    }

    pub(super) fn drive_expression(
        &mut self,
        machine: &mut ExpressionMachine,
        span: Span,
    ) -> Result<ExpressionProgress, VmEvent> {
        machine.refresh_xml_retained_bytes();
        self.active_receivers.push(None);
        let result = self.drive_expression_inner(machine, span);
        if !self.data_table_row_captures.is_empty() {
            if result.is_ok() {
                self.refresh_active_receiver_context(machine);
            } else {
                *self.active_receivers.last_mut().unwrap() = None;
            }
        }
        self.prune_data_table_row_captures();
        self.active_receivers.pop();
        result
    }

    fn drive_expression_inner(
        &mut self,
        machine: &mut ExpressionMachine,
        span: Span,
    ) -> Result<ExpressionProgress, VmEvent> {
        let mut active_depth = 0;
        loop {
            if active_depth != machine.frames.len() {
                self.refresh_active_receiver_context(machine);
                active_depth = machine.frames.len();
            }
            let completed = {
                let Some(frame) = machine.frames.last() else {
                    return Err(self.fault(
                        "E_EXPR_STATE",
                        "expression machine has no active frame",
                        span,
                    ));
                };
                if frame.pc < frame.code.len() {
                    None
                } else if frame.stack.len() == 1 {
                    // Completing a sink can push a different frame at the same depth.
                    active_depth = 0;
                    let mut frame = machine.frames.pop().expect("checked expression frame");
                    Some((frame.stack.pop().unwrap_or_default(), frame.sink))
                } else {
                    return Err(self.fault("E_EXPR_RESULT", "invalid expression result", span));
                }
            };
            if let Some((value, sink)) = completed {
                match sink {
                    ExpressionSink::Root => return Ok(ExpressionProgress::Complete(value)),
                    ExpressionSink::Push => machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                    ExpressionSink::Truthy => machine
                        .push_value(Value::Int(i64::from(value.truthy())))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                    ExpressionSink::Falsy => machine
                        .push_value(Value::Int(i64::from(!value.truthy())))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                    ExpressionSink::BinaryRightFirst { operation, right } => {
                        let value = self.binary(operation, value, right, span)?;
                        machine
                            .push_value(value)
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DynamicVarSetApply {
                        variable,
                        prefix,
                        dimensions,
                        value,
                        first,
                        last,
                        mut flat,
                        mut index,
                        set_all,
                    } => {
                        const CHUNK: usize = 256;
                        let mut writes = 0;
                        let prefix_count = dimensions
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
                            })?;
                        while flat < prefix_count && writes < CHUNK {
                            let mut target = prefix.clone();
                            if set_all {
                                target
                                    .extend(unflatten_index(&dimensions, flat).unwrap_or_default());
                            }
                            target.push(index);
                            self.set_checked(variable, target, value.clone(), span)?;
                            writes += 1;
                            index += 1;
                            if index >= last {
                                flat += 1;
                                index = first;
                            }
                        }
                        if flat < prefix_count {
                            machine.push(
                                vec![ExprOp::Int(0)].into(),
                                ExpressionSink::DynamicVarSetApply {
                                    variable,
                                    prefix,
                                    dimensions,
                                    value,
                                    first,
                                    last,
                                    flat,
                                    index,
                                    set_all,
                                },
                            );
                            return Ok(ExpressionProgress::Suspended(VmEvent::Yield));
                        }
                        machine
                            .push_value(Value::Int(1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::BuiltinArgument {
                        builtin,
                        arguments,
                        next,
                        mut values,
                        order,
                        mut map_set_generation,
                        mut data_table_generation,
                        sprite_identity,
                        selected_sprite_identity,
                    } => {
                        values.push(value);
                        if matches!(
                            builtin,
                            builtin_id::SPRITESETPOS
                                | builtin_id::SPRITEMOVE
                                | builtin_id::SPRITEGETCOLOR
                                | builtin_id::GGETCOLOR
                        ) && arguments.len() == 3
                            && values.len() == 2
                            && i32::try_from(values[1].as_int()).is_err()
                        {
                            self.record_builtin(builtin);
                            return Err(self.fault(
                                "E_HOST_REQUEST",
                                "graphics argument 2 out of range",
                                span,
                            ));
                        }
                        if builtin == builtin_id::ENCODETOUNI
                            && (1..=2).contains(&arguments.len())
                            && values.len() == 1
                            && values[0].as_era_string().is_empty()
                        {
                            self.record_builtin(builtin);
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        if builtin == builtin_id::VARSIZE
                            && arguments.len() == 2
                            && values.len() == 1
                        {
                            self.record_builtin(builtin);
                            self.varsize_target(&values[0], span)?;
                        }
                        if builtin == builtin_id::GETNUMB
                            && arguments.len() == 2
                            && values.len() == 1
                        {
                            self.record_builtin(builtin);
                            let variable = dynamic_name_string(&values[0])
                                .and_then(|name| self.resolve_variable_name(&name));
                            if let Some(variable) = variable {
                                if self
                                    .resolved_layout(variable)
                                    .is_some_and(|layout| layout.forbidden)
                                {
                                    return Err(self.fault(
                                        "E_FORBIDDEN_VARIABLE",
                                        "variable is prohibited by VariableSize.csv",
                                        span,
                                    ));
                                }

                                machine.push(
                                    arguments[1].clone(),
                                    ExpressionSink::GetNumBKey {
                                        variable,
                                        name: arguments[0].clone(),
                                    },
                                );
                            } else {
                                machine.push(arguments[0].clone(), ExpressionSink::GetNumBInvalid);
                            }
                            continue;
                        }
                        let missing_map_from_xml = builtin == builtin_id::MAP_FROMXML
                            && arguments.len() == 2
                            && values.len() == 1
                            && !self
                                .data
                                .string_maps
                                .contains_key(&values[0].as_era_string());
                        if missing_map_from_xml {
                            machine
                                .push_value(Value::Int(0))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        let missing_data_table_guard = if values.len() == 1 {
                            let valid_arity = match builtin {
                                builtin_id::DT_NOCASE
                                | builtin_id::DT_COLUMN_EXIST
                                | builtin_id::DT_COLUMN_REMOVE => arguments.len() == 2,
                                builtin_id::DT_COLUMN_ADD => (2..=4).contains(&arguments.len()),
                                builtin_id::DT_ROW_ADD => {
                                    !arguments.is_empty() && !arguments.len().is_multiple_of(2)
                                }
                                builtin_id::DT_ROW_SET => {
                                    arguments.len() >= 2 && arguments.len().is_multiple_of(2)
                                }
                                builtin_id::DT_ROW_REMOVE => arguments.len() == 2,
                                builtin_id::DT_CELL_GET
                                | builtin_id::DT_CELL_GETS
                                | builtin_id::DT_CELL_ISNULL => (3..=4).contains(&arguments.len()),
                                builtin_id::DT_CELL_SET => (3..=5).contains(&arguments.len()),
                                _ => false,
                            };
                            valid_arity
                                && !self
                                    .data
                                    .data_tables
                                    .contains_key(&values[0].as_era_string())
                        } else {
                            false
                        };
                        if missing_data_table_guard {
                            let result = match builtin {
                                builtin_id::DT_CELL_GET => Value::Int(0),
                                builtin_id::DT_CELL_GETS => Value::String(EraString::new()),
                                builtin_id::DT_CELL_ISNULL => Value::Int(-1),
                                _ => Value::Int(-1),
                            };
                            machine
                                .push_value(result)
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        let capture_map_receiver = matches!(
                            builtin,
                            builtin_id::MAP_GET
                                | builtin_id::MAP_HAS
                                | builtin_id::MAP_SET
                                | builtin_id::MAP_REMOVE
                        ) && values.len() == 1
                            && arguments.len()
                                == if builtin == builtin_id::MAP_SET { 3 } else { 2 };
                        if capture_map_receiver {
                            let name = values[0].as_era_string();
                            let Some(generation) = self.capture_map_generation(&name) else {
                                let result = match builtin {
                                    builtin_id::MAP_GET => Value::String(EraString::new()),
                                    builtin_id::MAP_HAS | builtin_id::MAP_REMOVE => Value::Int(-1),
                                    builtin_id::MAP_SET => Value::Int(-1),
                                    _ => unreachable!("validated MAP receiver builtin"),
                                };
                                machine
                                    .push_value(result)
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                                continue;
                            };
                            map_set_generation = Some(generation);
                        }
                        let cell_capture_ready = match order {
                            BuiltinArgumentOrder::DataTableCellGet => {
                                arguments.len() != 4 || values.len() >= 2
                            }
                            BuiltinArgumentOrder::DataTableCellSet => {
                                arguments.len() != 5 || values.len() >= 2
                            }
                            _ => true,
                        };
                        if data_table_generation.is_none()
                            && !values.is_empty()
                            && cell_capture_ready
                            && matches!(
                                builtin,
                                builtin_id::DT_NOCASE
                                    | builtin_id::DT_COLUMN_ADD
                                    | builtin_id::DT_COLUMN_EXIST
                                    | builtin_id::DT_COLUMN_REMOVE
                                    | builtin_id::DT_ROW_ADD
                                    | builtin_id::DT_ROW_SET
                                    | builtin_id::DT_ROW_REMOVE
                                    | builtin_id::DT_CELL_GET
                                    | builtin_id::DT_CELL_GETS
                                    | builtin_id::DT_CELL_ISNULL
                                    | builtin_id::DT_CELL_SET
                            )
                        {
                            data_table_generation =
                                self.capture_data_table_generation(&values[0].as_era_string());
                        }
                        if matches!(
                            builtin,
                            builtin_id::DT_CELL_GET
                                | builtin_id::DT_CELL_GETS
                                | builtin_id::DT_CELL_ISNULL
                                | builtin_id::DT_CELL_SET
                        ) && arguments.len()
                            == if builtin == builtin_id::DT_CELL_SET {
                                5
                            } else {
                                4
                            }
                            && values.len() == 2
                            && data_table_generation.is_none()
                        {
                            self.record_builtin(builtin);
                            return Err(self.fault(
                                "E_DT_TABLE",
                                "DataTable disappeared while evaluating asId",
                                span,
                            ));
                        }
                        if builtin == builtin_id::DT_CELL_SET
                            && ((arguments.len() == 4 && values.len() == 3)
                                || (arguments.len() == 5 && values.len() == 4))
                        {
                            self.record_builtin(builtin);
                            let as_id = arguments.len() == 5 && values[1].as_int() != 0;
                            let offset = usize::from(arguments.len() == 5);
                            let name = values[0].as_era_string();
                            let row = values[1 + offset].as_int();
                            let column = values[2 + offset].as_era_string();
                            let value_type =
                                brera_core::infer_expression_type(&self.program, &arguments[3]);
                            match self.preflight_data_table_cell_set(
                                &name,
                                data_table_generation,
                                (row, as_id),
                                &column,
                                value_type,
                                span,
                            )? {
                                DataTableCellSetPreflight::Value(result) => {
                                    machine.push_value(Value::Int(result)).map_err(|message| {
                                        self.fault("E_EXPR_STATE", message, span)
                                    })?;
                                }
                                DataTableCellSetPreflight::Capture(row_capture, expected_type) => {
                                    machine.push(
                                        arguments[3].clone(),
                                        ExpressionSink::DataTableCellSetValue {
                                            row_capture,
                                            column,
                                            expected_type: Some(expected_type),
                                        },
                                    );
                                }
                            }
                            continue;
                        }
                        if builtin == builtin_id::DT_COLUMN_ADD
                            && (3..=4).contains(&arguments.len())
                            && values.len() == 2
                            && self
                                .data_table_for_generation(
                                    &values[0].as_era_string(),
                                    data_table_generation,
                                )
                                .is_some_and(|table| {
                                    table.column_index_era(&values[1].as_era_string()).is_some()
                                })
                        {
                            self.record_builtin(builtin);
                            machine
                                .push_value(Value::Int(0))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        if builtin == builtin_id::DT_COLUMN_ADD
                            && arguments.len() == 4
                            && values.len() == 3
                        {
                            let kind = match &values[2] {
                                Value::Int(code) => DataKind::from_code(*code),
                                Value::Text(name) => DataKind::from_name(&name.to_string_lossy()),
                                Value::Empty => None,
                            };
                            if kind.is_none() {
                                self.record_builtin(builtin);
                                return Err(self.fault(
                                    "E_DT_TYPE",
                                    "DT_COLUMN_ADD received an unsupported column type",
                                    span,
                                ));
                            }
                        }
                        if builtin == builtin_id::DT_FROMXML
                            && arguments.len() == 3
                            && values.len() == 2
                        {
                            let name = values[0].as_era_string();
                            let valid = name.as_str().is_some_and(|name| {
                                strict_xml_text(&values[1]).is_ok_and(|schema| {
                                    crate::data_table_xml::preflight_schema(name, &schema).is_ok()
                                })
                            });
                            if !valid {
                                self.record_builtin(builtin);
                                if values
                                    .iter()
                                    .any(|value| value.as_string().contains("<!DOCTYPE"))
                                {
                                    self.record_approximation(
                                        "DT_FROMXML",
                                        "secure-xml-no-dtd",
                                        span,
                                    );
                                }
                                self.record_approximation(
                                    "DT_FROMXML",
                                    "canonical-datatable-xml",
                                    span,
                                );
                                machine
                                    .push_value(Value::Int(0))
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                                continue;
                            }
                        }
                        if builtin == builtin_id::COLOR_FROMRGB
                            && arguments.len() == 3
                            && values.len() < 3
                            && values
                                .last()
                                .is_some_and(|value| !(0..=255).contains(&value.as_int()))
                        {
                            self.record_builtin(builtin);
                            return Err(self.fault(
                                "E_BUILTIN_RANGE",
                                "COLOR_FROMRGB components must be 0..=255",
                                span,
                            ));
                        }
                        if values.len() == 1
                            && matches!(builtin, builtin_id::CONVERT | builtin_id::STRCOUNT)
                        {
                            let validation = match builtin {
                                builtin_id::CONVERT => brera_core::evaluate_pure_builtin(
                                    builtin,
                                    &[Value::Int(0), values[0].clone()],
                                ),
                                builtin_id::STRCOUNT => brera_core::evaluate_pure_builtin(
                                    builtin,
                                    &[
                                        Value::String(brera_core::EraString::new()),
                                        values[0].clone(),
                                    ],
                                ),
                                _ => unreachable!(),
                            };
                            if let Err(error) = validation {
                                return Err(self.fault(error.code, &error.message, span));
                            }
                        }
                        if builtin == builtin_id::ALLSAMES
                            && values.len() >= 2
                            && same_builtin_value_type(&values[0], values.last().unwrap())
                            && values.first() != values.last()
                        {
                            machine
                                .push_value(Value::Int(0))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        if let Some(argument_index) = order.source_index(next, arguments.len()) {
                            let argument = arguments[argument_index].clone();
                            if let Some((request, continuation, expect_created, failure)) =
                                graphics_guard::graphics_argument_guard(
                                    builtin,
                                    arguments.len(),
                                    &values,
                                )
                            {
                                let sink = ExpressionSink::BuiltinArgument {
                                    builtin,
                                    arguments,
                                    next: next + 1,
                                    values,
                                    order,
                                    map_set_generation,
                                    data_table_generation,
                                    sprite_identity,
                                    selected_sprite_identity,
                                };
                                machine.push(
                                    Vec::new().into(),
                                    ExpressionSink::BuiltinGraphicsGuard {
                                        expression: argument,
                                        sink: Box::new(sink),
                                        expect_created,
                                        failure,
                                    },
                                );
                                self.pending_sprite_generation = None;
                                let event = self
                                    .suspend_host_with(request, continuation, span)
                                    .map_err(|fault| VmEvent::Fault { fault })?;
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                            machine.push(
                                argument,
                                ExpressionSink::BuiltinArgument {
                                    builtin,
                                    arguments,
                                    next: next + 1,
                                    values,
                                    order,
                                    map_set_generation,
                                    data_table_generation,
                                    sprite_identity,
                                    selected_sprite_identity,
                                },
                            );
                        } else if builtin == builtin_id::STRFORM {
                            let source = values
                                .first()
                                .map(brera_core::__internal::dynamic_source)
                                .ok_or_else(|| {
                                    self.fault(
                                        "E_BUILTIN_ARITY",
                                        "STRFORM expects 1..=1 arguments, got 0",
                                        span,
                                    )
                                })?;
                            let form = self
                                .compile_dynamic_form(&source, span)
                                .map_err(|fault| VmEvent::Fault { fault })?;
                            machine.push(form, ExpressionSink::Push);
                        } else {
                            let values = order.restore_source_order(values);
                            let result = if matches!(
                                builtin,
                                builtin_id::MAP_GET
                                    | builtin_id::MAP_HAS
                                    | builtin_id::MAP_SET
                                    | builtin_id::MAP_REMOVE
                            ) {
                                self.eval_map_builtin_with_generation(
                                    builtin,
                                    &values,
                                    BUILTINS[builtin as usize].name,
                                    span,
                                    map_set_generation,
                                )
                                .unwrap_or_else(|| {
                                    Err(self.fault(
                                        "E_EXPR_STATE",
                                        "unknown MAP receiver builtin",
                                        span,
                                    ))
                                })
                            } else if matches!(
                                builtin,
                                builtin_id::DT_NOCASE
                                    | builtin_id::DT_COLUMN_ADD
                                    | builtin_id::DT_COLUMN_EXIST
                                    | builtin_id::DT_COLUMN_REMOVE
                                    | builtin_id::DT_ROW_ADD
                                    | builtin_id::DT_ROW_SET
                                    | builtin_id::DT_ROW_REMOVE
                                    | builtin_id::DT_CELL_GET
                                    | builtin_id::DT_CELL_GETS
                                    | builtin_id::DT_CELL_ISNULL
                                    | builtin_id::DT_CELL_SET
                            ) {
                                self.eval_data_table_builtin_with_generation(
                                    builtin,
                                    &values,
                                    BUILTINS[builtin as usize].name,
                                    span,
                                    data_table_generation,
                                )
                                .unwrap_or_else(|| {
                                    Err(self.fault(
                                        "E_EXPR_STATE",
                                        "unknown DataTable builtin",
                                        span,
                                    ))
                                })
                            } else {
                                self.eval_machine_builtin_with_sprite_identity(
                                    builtin,
                                    &values,
                                    span,
                                    sprite_identity,
                                    selected_sprite_identity,
                                )
                            };
                            match result {
                                Ok(value) => machine
                                    .push_value(value)
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                                Err(event @ VmEvent::HostRequest { .. }) => {
                                    return Ok(ExpressionProgress::Suspended(event));
                                }
                                Err(event) => return Err(event),
                            }
                        }
                    }
                    ExpressionSink::BuiltinGraphicsGuard {
                        expression,
                        mut sink,
                        expect_created,
                        failure,
                    } => {
                        if let Some(generation) = self.pending_sprite_generation.take() {
                            match sink.as_mut() {
                                ExpressionSink::BuiltinArgument {
                                    builtin,
                                    values,
                                    selected_sprite_identity,
                                    ..
                                } if *builtin == builtin_id::CBGSETBUTTONSPRITE
                                    && values.len() == 3 =>
                                {
                                    *selected_sprite_identity = Some(generation);
                                }
                                ExpressionSink::BuiltinArgument {
                                    sprite_identity, ..
                                }
                                | ExpressionSink::BuiltinColorMatrix {
                                    sprite_identity, ..
                                } => *sprite_identity = Some(generation),
                                _ => {}
                            }
                        }
                        if expect_created.is_none_or(|expected| (value.as_int() != 0) == expected) {
                            machine.push(expression, *sink);
                        } else {
                            machine
                                .push_value(Value::Int(failure))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::StatementGraphicsArgument { mut state } => {
                        state.values.push(value);
                        state.guarded = false;
                        if let Some(event) =
                            self.advance_statement_graphics(machine, state, span)?
                        {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::StatementGraphicsGuard {
                        mut state,
                        expect_created,
                        failure,
                    } => {
                        if let Some(generation) = self.pending_sprite_generation.take() {
                            if state.command == GraphicsCommand::CbgSetButtonSprite
                                && state.values.len() == 3
                            {
                                state.selected_sprite_identity = Some(generation);
                            } else {
                                state.sprite_identity = Some(generation);
                            }
                        }
                        if expect_created.is_none_or(|expected| (value.as_int() != 0) == expected) {
                            if let Some(event) =
                                self.advance_statement_graphics(machine, state, span)?
                            {
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                        } else {
                            self.store_host_result(failure, String::new());
                            machine
                                .push_value(Value::Empty)
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::StatementGraphicsResult => {
                        machine
                            .push_value(Value::Empty)
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::MutateIndex {
                        target,
                        delta,
                        postfix,
                        next,
                        mut values,
                    } => {
                        values.push(self.variable_index(
                            target.variable,
                            values.len(),
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::MutateIndex {
                                    target,
                                    delta,
                                    postfix,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            self.finish_expression_mutation(
                                machine,
                                target.variable,
                                values,
                                delta,
                                postfix,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::ReplaceSource { request } => {
                        let source = value.as_era_string();
                        if let Some(mode) = request.mode.clone() {
                            machine.push(mode, ExpressionSink::ReplaceMode { request, source });
                        } else {
                            let pattern = request.pattern.clone();
                            machine.push(
                                pattern,
                                ExpressionSink::ReplacePattern {
                                    request,
                                    source,
                                    mode: 0,
                                },
                            );
                        }
                    }
                    ExpressionSink::ReplaceMode { request, source } => {
                        let mode = i64::from(value.as_int() as i32);
                        let pattern = request.pattern.clone();
                        machine.push(
                            pattern,
                            ExpressionSink::ReplacePattern {
                                request,
                                source,
                                mode,
                            },
                        );
                    }
                    ExpressionSink::ReplacePattern {
                        request,
                        source,
                        mode,
                    } => {
                        let pattern = value.as_era_string();
                        if mode != 2 {
                            self.cached_regex_era("REPLACE", &pattern, "E_BUILTIN_REGEX", span)?;
                        }
                        if mode == 1 {
                            let result = self.replace_from_array(
                                &source,
                                &pattern,
                                request.replacement_variable,
                                span,
                            )?;
                            machine
                                .push_value(Value::String(result))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else {
                            machine.push(
                                request.replacement,
                                ExpressionSink::ReplaceReplacement {
                                    source,
                                    pattern,
                                    mode,
                                },
                            );
                        }
                    }
                    ExpressionSink::ReplaceReplacement {
                        source,
                        pattern,
                        mode,
                    } => {
                        let replacement = value.as_era_string();
                        let result = if mode == 2 {
                            if pattern.is_empty() {
                                return Err(self.fault(
                                    "E_REPLACE_PATTERN",
                                    "REPLACE literal pattern must not be empty",
                                    span,
                                ));
                            }
                            brera_core::decode_regex_text(
                                &brera_core::encode_regex_text(&source).replace(
                                    &brera_core::encode_regex_text(&pattern),
                                    &brera_core::encode_regex_text(&replacement),
                                ),
                            )
                        } else {
                            self.regex_replace(&source, &pattern, &replacement, span)?
                        };
                        machine
                            .push_value(Value::String(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::BuiltinColorMatrix {
                        builtin,
                        expressions,
                        argument_count,
                        matrix,
                        next,
                        mut values,
                        sprite_identity,
                    } => {
                        values.push(value);
                        if let Some(expression) = expressions.get(next).cloned() {
                            if let Some((request, continuation, expect_created, failure)) =
                                graphics_guard::graphics_argument_guard(
                                    builtin,
                                    argument_count,
                                    &values,
                                )
                            {
                                let sink = ExpressionSink::BuiltinColorMatrix {
                                    builtin,
                                    expressions,
                                    argument_count,
                                    matrix,
                                    next: next + 1,
                                    values,
                                    sprite_identity,
                                };
                                machine.push(
                                    Vec::new().into(),
                                    ExpressionSink::BuiltinGraphicsGuard {
                                        expression,
                                        sink: Box::new(sink),
                                        expect_created,
                                        failure,
                                    },
                                );
                                self.pending_sprite_generation = None;
                                let event = self
                                    .suspend_host_with(request, continuation, span)
                                    .map_err(|fault| VmEvent::Fault { fault })?;
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                            machine.push(
                                expression,
                                ExpressionSink::BuiltinColorMatrix {
                                    builtin,
                                    expressions,
                                    argument_count,
                                    matrix,
                                    next: next + 1,
                                    values,
                                    sprite_identity,
                                },
                            );
                        } else {
                            let index_values = values.split_off(argument_count);
                            let indices =
                                self.resolve_value_indices(matrix, &index_values, span)?;
                            let (error, name) = if builtin == builtin_id::GDRAWSPRITE {
                                ("E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE")
                            } else {
                                ("E_GDRAWG_COLOR_MATRIX", "GDRAWG")
                            };
                            values.extend(
                                self.color_matrix_values(matrix, indices, error, name, span)?,
                            );
                            match self.eval_machine_builtin_with_sprite_identity(
                                builtin,
                                &values,
                                span,
                                sprite_identity,
                                None,
                            ) {
                                Ok(value) => machine
                                    .push_value(value)
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                                Err(event @ VmEvent::HostRequest { .. }) => {
                                    return Ok(ExpressionProgress::Suspended(event));
                                }
                                Err(event) => return Err(event),
                            }
                        }
                    }
                    ExpressionSink::IndexedArgument {
                        variable,
                        indices,
                        next,
                        mut values,
                    } => {
                        values.push(self.variable_index(
                            variable,
                            values.len(),
                            indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::IndexedArgument {
                                    variable,
                                    indices,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let value = self.get_checked(variable, &values, span)?;
                            let translation = machine.active_translation();
                            let table = if translation.all_reads {
                                Some(brera_core::TranslationTable::All)
                            } else {
                                self.translation_table_for_variable(variable)
                            };
                            let value = match table {
                                Some(table) => {
                                    self.translate_read(value, table, translation.try_translate)
                                }
                                None => value,
                            };
                            machine
                                .push_value(value)
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::FunctionArgument {
                        function,
                        mut jobs,
                        next,
                        mut values,
                    } => {
                        let Some(job) = jobs.get(next - 1) else {
                            return Err(self.fault(
                                "E_EXPR_STATE",
                                "expression call argument continuation is invalid",
                                span,
                            ));
                        };
                        values[job.index] = Some(PreparedCallArgument::Value(value));
                        if let Some(code) = jobs.get_mut(next).and_then(|job| job.code.take()) {
                            machine.push(
                                code,
                                ExpressionSink::FunctionArgument {
                                    function,
                                    jobs,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            return Ok(ExpressionProgress::Call { function, values });
                        }
                    }
                    ExpressionSink::GetNumKey {
                        variable,
                        dimension,
                    } => {
                        let key = value.as_era_string();
                        if let Some(dimension) = dimension {
                            machine
                                .push(dimension, ExpressionSink::GetNumDimension { variable, key });
                        } else {
                            let value = self.named_index(variable, &key, None, span)?;
                            machine
                                .push_value(Value::Int(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::GetNumDimension { variable, key } => {
                        let value = self.named_index(variable, &key, Some(value.as_int()), span)?;
                        machine
                            .push_value(Value::Int(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::GetNumDimensionFirst { variable, key } => {
                        machine.push(
                            key,
                            ExpressionSink::GetNumKeyAfterDimension {
                                variable,
                                dimension: value.as_int(),
                            },
                        );
                    }
                    ExpressionSink::GetNumKeyAfterDimension {
                        variable,
                        dimension,
                    } => {
                        let result = self.named_index(
                            variable,
                            &value.as_era_string(),
                            Some(dimension),
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::GetNumBKey { variable, name } => {
                        machine.push(
                            name,
                            ExpressionSink::GetNumBName {
                                variable,
                                key: value.as_era_string(),
                            },
                        );
                    }
                    ExpressionSink::GetNumBName { variable, key } => {
                        let result = self.getnumb_index(variable, &key, &value, span)?;
                        machine
                            .push_value(Value::Int(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::GetNumBInvalid => {
                        let name = dynamic_name_string(&value)
                            .unwrap_or_else(|| "<invalid UTF-16>".into());
                        return Err(self.fault(
                            "E_GETNUMB_VARIABLE",
                            &format!("GETNUMB variable does not exist: {name}"),
                            span,
                        ));
                    }
                    ExpressionSink::FormatValue {
                        width,
                        left,
                        translate_all,
                        numeric,
                    } => {
                        let value = if translate_all {
                            let context = machine.active_translation();
                            self.translate_all_for_form(value, true, !context.suppress_all_fallback)
                        } else {
                            value
                        };
                        machine.push(
                            width,
                            ExpressionSink::FormatWidth {
                                text: value.into_era_string(),
                                left,
                                numeric,
                            },
                        );
                    }
                    ExpressionSink::FormatWidth {
                        text,
                        left,
                        numeric,
                    } => {
                        let amount = value.as_int();
                        if numeric && amount < 0 {
                            return Err(self.fault(
                                "E_FORM_WIDTH",
                                "numeric form width cannot be negative",
                                span,
                            ));
                        }
                        if !numeric && amount < 0 {
                            machine
                                .push_value(Value::Text(text))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        let width = amount.unsigned_abs().min(MAX_TEXT_WIDTH as u64) as usize;
                        let padding = width.saturating_sub(encoded_length(
                            &text,
                            self.program.project_config.east_asian_language,
                        ) as usize);
                        let spaces = brera_core::EraString::from(" ".repeat(padding));
                        let value = if left {
                            text.concat_owned(spaces)
                        } else {
                            spaces.concat_owned(text)
                        };
                        machine
                            .push_value(Value::Text(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DynamicVariableName {
                        operation,
                        value: set_value,
                        name,
                    } => {
                        let source = value.as_string();
                        machine.push(
                            name.clone(),
                            ExpressionSink::DynamicVariableNameRepeat {
                                operation,
                                source,
                                value: set_value,
                            },
                        );
                    }
                    ExpressionSink::DynamicVariableNameRepeat {
                        operation,
                        source,
                        value: set_value,
                    } => {
                        let Some(target_source) = dynamic_name_string(&value) else {
                            return Err(self.fault(
                                "E_DYNAMIC_VARIABLE",
                                "dynamic variable name contains invalid UTF-16",
                                span,
                            ));
                        };
                        let target = self.dynamic_variable_target(&target_source, span)?;
                        if matches!(operation, DynamicVariableOperation::Set) {
                            let variable = self.resolve_reference_checked(target.variable, span)?;
                            let layout = self.resolved_layout(variable).ok_or_else(|| {
                                self.fault(
                                    "E_DYNAMIC_VARIABLE",
                                    "dynamic variable does not exist",
                                    span,
                                )
                            })?;
                            if layout.forbidden {
                                return Err(self.fault(
                                    "E_FORBIDDEN_VARIABLE",
                                    "variable is prohibited by VariableSize.csv",
                                    span,
                                ));
                            }
                            if layout.constant {
                                return Err(self.fault(
                                    "E_CONST_WRITE",
                                    "cannot assign to a CONST variable",
                                    span,
                                ));
                            }
                            let value = set_value.ok_or_else(|| {
                                self.fault(
                                    "E_EXPR_STATE",
                                    "SETVAR expression is missing its value",
                                    span,
                                )
                            })?;
                            if brera_core::infer_expression_type(&self.program, &value)
                                .is_some_and(|value_type| value_type != layout.value_type)
                            {
                                return Err(self.fault(
                                    "E_SETVAR_TYPE",
                                    "SETVAR value type does not match its target",
                                    span,
                                ));
                            }
                            machine.push(
                                value,
                                ExpressionSink::DynamicVariableSetValue { source, target },
                            );
                        } else if let Some(index) = target.indices.first().cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DynamicVariableIndex {
                                    operation,
                                    source,
                                    target: target.clone(),
                                    next: 1,
                                    values: Vec::new(),
                                    value: set_value,
                                },
                            );
                        } else {
                            self.finish_dynamic_variable_expression(
                                machine,
                                DynamicVariableRequest {
                                    operation,
                                    source,
                                    target,
                                    raw: Vec::new(),
                                    value: set_value,
                                },
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicVariableIndex {
                        target,
                        operation,
                        source,
                        next,
                        mut values,
                        value: set_value,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DynamicVariableIndex {
                                    operation,
                                    source,
                                    target,
                                    next: next + 1,
                                    values,
                                    value: set_value,
                                },
                            );
                        } else {
                            self.finish_dynamic_variable_expression(
                                machine,
                                DynamicVariableRequest {
                                    operation,
                                    source,
                                    target,
                                    raw: values,
                                    value: set_value,
                                },
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicVariableSetValue { source, target } => {
                        if let Some(index) = target.indices.first().cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DynamicVariableSetIndex {
                                    source,
                                    target,
                                    next: 1,
                                    values: Vec::new(),
                                    value,
                                },
                            );
                        } else {
                            self.finish_dynamic_variable_set(
                                machine,
                                &source,
                                target.variable,
                                Vec::new(),
                                value,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicVariableSetIndex {
                        source,
                        target,
                        next,
                        mut values,
                        value: set_value,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DynamicVariableSetIndex {
                                    source,
                                    target,
                                    next: next + 1,
                                    values,
                                    value: set_value,
                                },
                            );
                        } else {
                            self.finish_dynamic_variable_set(
                                machine,
                                &source,
                                target.variable,
                                values,
                                set_value,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicVariableSet {
                        variable,
                        indices,
                        value_type,
                    } => {
                        let compatible = matches!(
                            (value_type, &value),
                            (ValueType::Integer, Value::Int(_))
                                | (ValueType::String, Value::Text(_))
                        );
                        if !compatible {
                            return Err(self.fault(
                                "E_SETVAR_TYPE",
                                "SETVAR value type does not match its target",
                                span,
                            ));
                        }
                        self.set_checked(variable, indices, value, span)?;
                        machine
                            .push_value(Value::Int(1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DynamicVarSetName { input, name } => {
                        let source = value.as_string();
                        machine.push(
                            name,
                            ExpressionSink::DynamicVarSetNameRepeat { input, source },
                        );
                    }
                    ExpressionSink::DynamicVarSetNameRepeat { input, source } => {
                        let Some(target_source) = dynamic_name_string(&value) else {
                            return Err(self.fault(
                                "E_DYNAMIC_VARIABLE",
                                "dynamic variable name contains invalid UTF-16",
                                span,
                            ));
                        };
                        let target = self.dynamic_variable_target(&target_source, span)?;
                        self.start_dynamic_varset_arguments(machine, source, target, input, span)?;
                    }
                    ExpressionSink::DynamicVarSetIndex {
                        target,
                        source,
                        next,
                        mut values,
                        arguments,
                        has_value,
                        has_set_all_dimensions,
                        has_start,
                        has_end,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DynamicVarSetIndex {
                                    source,
                                    target,
                                    next: next + 1,
                                    values,
                                    arguments,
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
                                values,
                                arguments,
                                has_value,
                                has_set_all_dimensions,
                                has_start,
                                has_end,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicVarSetArgument {
                        source,
                        target,
                        expressions,
                        next,
                        mut values,
                        has_value,
                        has_set_all_dimensions,
                        has_start,
                        has_end,
                    } => {
                        values.push(value);
                        if let Some(expression) = expressions.get(next).cloned() {
                            machine.push(
                                expression,
                                ExpressionSink::DynamicVarSetArgument {
                                    source,
                                    target,
                                    expressions,
                                    next: next + 1,
                                    values,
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
                                    arguments: values,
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
                                values,
                                has_value,
                                has_set_all_dimensions,
                                has_start,
                                has_end,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DynamicMethodName {
                        string_result,
                        fallback,
                        arguments,
                    } => {
                        let Some(raw_name) = dynamic::dynamic_call_name(&value) else {
                            if let Some(fallback) = fallback {
                                machine.push(fallback, ExpressionSink::Push);
                                continue;
                            }
                            return Err(self.fault(
                                "E_GETMETH_TARGET",
                                "unknown expression function <invalid UTF-16 name>",
                                span,
                            ));
                        };
                        let Some(function) = self.dynamic_function_id(&raw_name) else {
                            let name = self.program.project_config.function_name_key(&raw_name);
                            if self.skipped_function(&raw_name) {
                                return Err(self.fault(
                                    "E_CALL_SKIPPED",
                                    &format!("function {name} was excluded after a compile error"),
                                    span,
                                ));
                            }
                            if let Some(fallback) = fallback {
                                machine.push(fallback, ExpressionSink::Push);
                                continue;
                            }
                            return Err(self.fault(
                                "E_GETMETH_TARGET",
                                &format!("unknown expression function {name}"),
                                span,
                            ));
                        };
                        let Some(target) = self.program.function(function) else {
                            return Err(self.fault(
                                "E_GETMETH_TARGET",
                                "invalid expression function id",
                                span,
                            ));
                        };
                        let expected = if string_result {
                            ValueType::String
                        } else {
                            ValueType::Integer
                        };
                        if target.event || target.return_type != Some(expected) {
                            return Err(self.fault(
                                "E_GETMETH_KIND",
                                &format!(
                                    "{} has the wrong expression-function return type",
                                    raw_name.trim()
                                ),
                                span,
                            ));
                        }
                        let (values, mut jobs) =
                            self.prepare_scheduled_arguments(function, &arguments, span)?;
                        if let Some(code) = jobs.first_mut().and_then(|job| job.code.take()) {
                            machine.push(
                                code,
                                ExpressionSink::FunctionArgument {
                                    function,
                                    jobs,
                                    next: 1,
                                    values,
                                },
                            );
                        } else {
                            return Ok(ExpressionProgress::Call { function, values });
                        }
                    }
                    ExpressionSink::EnumerateKeyword {
                        registry,
                        operation,
                        output,
                    } => {
                        let keyword = dynamic_name_string(&value).unwrap_or_default();
                        if let Some(output) = output {
                            if let Some(index) = output.indices.first().cloned() {
                                machine.push(
                                    index,
                                    ExpressionSink::EnumerateOutputIndex {
                                        registry,
                                        operation,
                                        keyword,
                                        output,
                                        next: 1,
                                        values: Vec::new(),
                                    },
                                );
                            } else {
                                let value = self.finish_enumerate_names(
                                    registry,
                                    operation,
                                    &keyword,
                                    Some((output.variable, Vec::new())),
                                    span,
                                )?;
                                machine
                                    .push_value(Value::Int(value))
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            }
                        } else {
                            let value = self.finish_enumerate_names(
                                registry, operation, &keyword, None, span,
                            )?;
                            machine
                                .push_value(Value::Int(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::EnumerateOutputIndex {
                        registry,
                        operation,
                        keyword,
                        output,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            output.variable,
                            dimension,
                            output.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = output.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::EnumerateOutputIndex {
                                    registry,
                                    operation,
                                    keyword,
                                    output,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let value = self.finish_enumerate_names(
                                registry,
                                operation,
                                &keyword,
                                Some((output.variable, values)),
                                span,
                            )?;
                            machine
                                .push_value(Value::Int(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::EnumFilesDirectory {
                        pattern,
                        recursive,
                        output,
                    } => {
                        let Some(directory) = enum_files_path(&value.as_string()) else {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        };
                        machine.push(
                            Vec::new().into(),
                            ExpressionSink::EnumFilesExists {
                                directory: directory.clone(),
                                pattern,
                                recursive,
                                output,
                            },
                        );
                        let event = self
                            .suspend_host_with(
                                HostRequest::DirectoryExists { path: directory },
                                HostContinuation::ExpressionEnumFilesExists,
                                span,
                            )
                            .map_err(|fault| VmEvent::Fault { fault })?;
                        return Ok(ExpressionProgress::Suspended(event));
                    }
                    ExpressionSink::EnumFilesExists {
                        directory,
                        pattern,
                        recursive,
                        output,
                    } => {
                        if !value.truthy() {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        if let Some(pattern) = pattern {
                            machine.push(
                                pattern,
                                ExpressionSink::EnumFilesPattern {
                                    directory,
                                    recursive,
                                    output,
                                },
                            );
                        } else if let Some(recursive) = recursive {
                            machine.push(
                                recursive,
                                ExpressionSink::EnumFilesRecursive {
                                    directory,
                                    pattern: "*".into(),
                                    output,
                                },
                            );
                        } else if let Some(event) = self.continue_enum_files(
                            machine,
                            directory,
                            "*".into(),
                            false,
                            output,
                            span,
                        )? {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::EnumFilesPattern {
                        directory,
                        recursive,
                        output,
                    } => {
                        let pattern = value.as_string();
                        if let Some(recursive) = recursive {
                            machine.push(
                                recursive,
                                ExpressionSink::EnumFilesRecursive {
                                    directory,
                                    pattern,
                                    output,
                                },
                            );
                        } else if let Some(event) = self
                            .continue_enum_files(machine, directory, pattern, false, output, span)?
                        {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::EnumFilesRecursive {
                        directory,
                        pattern,
                        output,
                    } => {
                        if let Some(event) = self.continue_enum_files(
                            machine,
                            directory,
                            pattern,
                            value.as_int() != 0,
                            output,
                            span,
                        )? {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::ArrayMultiSortExAscending { request } => {
                        self.continue_array_multi_sort_ex_fixed(
                            machine,
                            request,
                            value.as_int() != 0,
                            span,
                        )?;
                    }
                    ExpressionSink::ArrayMultiSortExFixed { request, ascending } => {
                        let fixed_length = value.as_int();
                        if fixed_length == 0 {
                            machine
                                .push_value(Value::Int(0))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else {
                            self.continue_array_multi_sort_ex_key(
                                machine,
                                request,
                                ascending,
                                fixed_length,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::ArrayMultiSortExKey {
                        arrays,
                        ascending,
                        fixed_length,
                    } => {
                        let Some(key_name) = dynamic_name_string(&value) else {
                            return Err(self.fault(
                                "E_ARRAYMSORTEX_KEY",
                                "ARRAYMSORTEX key variable does not exist",
                                span,
                            ));
                        };
                        let value = self.finish_array_multi_sort_ex(
                            None,
                            Some(key_name),
                            arrays,
                            ascending,
                            fixed_length,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::StringJoinDelimiter { request } => {
                        self.continue_string_join_start(
                            machine,
                            request,
                            value.as_era_string(),
                            span,
                        )?;
                    }
                    ExpressionSink::StringJoinStart { request, delimiter } => {
                        self.continue_string_join_count(
                            machine,
                            request,
                            delimiter,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::StringJoinCount {
                        request,
                        delimiter,
                        start,
                    } => {
                        self.continue_string_join_indices(
                            machine,
                            request,
                            delimiter,
                            start,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::StringJoinIndex {
                        request,
                        delimiter,
                        start,
                        count,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            request.target.variable,
                            dimension,
                            request.target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = request.target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::StringJoinIndex {
                                    request,
                                    delimiter,
                                    start,
                                    count,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let value = self.finish_string_join(
                                &request, &delimiter, start, count, values, span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::ArrayAggregateStart { request } => {
                        self.continue_array_aggregate_end(machine, request, value.as_int(), span)?;
                    }
                    ExpressionSink::ArrayAggregateEnd { request, start } => {
                        self.continue_array_aggregate_indices(
                            machine,
                            request,
                            start,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::ArrayAggregateIndex {
                        request,
                        start,
                        end,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            request.target.variable,
                            dimension,
                            request.target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = request.target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::ArrayAggregateIndex {
                                    request,
                                    start,
                                    end,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let value =
                                self.finish_array_aggregate(&request, start, end, values, span)?;
                            machine
                                .push_value(Value::Int(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::ArrayCountMinimum { mut request } => {
                        let Value::Int(minimum) = value else {
                            return Err(self.fault(
                                "E_ARRAY_COUNT_TYPE",
                                "INRANGE minimum must be an integer",
                                span,
                            ));
                        };
                        request.minimum = Some(minimum);
                        let upper = request.upper.clone().ok_or_else(|| {
                            self.fault(
                                "E_EXPR_STATE",
                                "INRANGE expression is missing its upper bound",
                                span,
                            )
                        })?;
                        machine.push(upper, ExpressionSink::ArrayCountMaximum { request });
                    }
                    ExpressionSink::ArrayCountMaximum { mut request } => {
                        let Value::Int(maximum) = value else {
                            return Err(self.fault(
                                "E_ARRAY_COUNT_TYPE",
                                "INRANGE maximum must be an integer",
                                span,
                            ));
                        };
                        request.maximum = Some(maximum);
                        self.continue_array_count_start(machine, request, span)?;
                    }
                    ExpressionSink::ArrayCountStart { request } => {
                        self.continue_array_count_end(machine, request, value.as_int(), span)?;
                    }
                    ExpressionSink::ArrayCountEnd { request, start } => {
                        self.continue_array_count_indices(
                            machine,
                            request,
                            start,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::ArrayCountIndex {
                        request,
                        start,
                        end,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            request.target.variable,
                            dimension,
                            request.target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = request.target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::ArrayCountIndex {
                                    request,
                                    start,
                                    end,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            self.continue_array_count_match(
                                machine, request, start, end, values, span,
                            )?;
                        }
                    }
                    ExpressionSink::ArrayCountMatchValue {
                        request,
                        start,
                        end,
                        prefix,
                    } => {
                        let result = self.finish_array_count(
                            &request,
                            start,
                            end,
                            prefix,
                            Some(value),
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::CharacterFindIndex {
                        request,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            request.target.variable,
                            dimension,
                            request.target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = request.target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::CharacterFindIndex {
                                    request,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let fixed = self.array_scan_prefix_values(
                                values,
                                &request.dimensions,
                                true,
                                true,
                                "character search",
                                span,
                            )?;
                            self.continue_character_find_start(machine, request, fixed, span)?;
                        }
                    }
                    ExpressionSink::CharacterFindStart { request, fixed } => {
                        self.continue_character_find_end(
                            machine,
                            request,
                            fixed,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::CharacterFindEnd {
                        request,
                        fixed,
                        start,
                    } => {
                        self.continue_character_find_value(
                            machine,
                            request,
                            fixed,
                            start,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::CharacterFindValue {
                        request,
                        fixed,
                        start,
                        end,
                    } => {
                        let result =
                            self.finish_character_find(&request, &fixed, start, end, value, span)?;
                        machine
                            .push_value(Value::Int(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::ArrayFindStart { request } => {
                        self.continue_array_find_end(machine, request, value.as_int(), span)?;
                    }
                    ExpressionSink::ArrayFindEnd { request, start } => {
                        self.continue_array_find_complete(
                            machine,
                            request,
                            start,
                            value.as_int(),
                            span,
                        )?;
                    }
                    ExpressionSink::ArrayFindComplete {
                        request,
                        start,
                        end,
                    } => {
                        self.continue_array_find_indices(
                            machine,
                            request,
                            start,
                            end,
                            value.as_int() != 0,
                            span,
                        )?;
                    }
                    ExpressionSink::ArrayFindIndex {
                        request,
                        start,
                        end,
                        complete,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            request.target.variable,
                            dimension,
                            request.target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = request.target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::ArrayFindIndex {
                                    request,
                                    start,
                                    end,
                                    complete,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            self.continue_array_find_value(
                                machine,
                                request,
                                (start, end, complete),
                                values,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::ArrayFindValue {
                        request,
                        start,
                        end,
                        complete,
                        prefix,
                    } => {
                        let result = self.finish_array_find(
                            &request,
                            (start, end, complete),
                            prefix,
                            value,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(result))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::MapGetKeysName { request } => {
                        let name = value.as_era_string();
                        let Some(generation) = self.capture_map_generation(&name) else {
                            machine
                                .push_value(Value::String(EraString::new()))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        };
                        if let Some(do_output) = request.do_output {
                            machine.push(
                                do_output,
                                ExpressionSink::MapGetKeysOutput {
                                    name,
                                    output: request.output,
                                    generation: Some(generation),
                                },
                            );
                        } else {
                            let value = self.finish_map_get_keys(
                                &name,
                                None,
                                None,
                                Some(generation),
                                span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::MapGetKeysOutput {
                        name,
                        output,
                        generation,
                    } => {
                        if value.as_int() == 0 {
                            machine
                                .push_value(Value::String(String::new()))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else if let Some(output) = output {
                            if let Some(index) = output.indices.first().cloned() {
                                machine.push(
                                    index,
                                    ExpressionSink::MapGetKeysIndex {
                                        name,
                                        output,
                                        generation,
                                        next: 1,
                                        values: Vec::new(),
                                    },
                                );
                            } else {
                                let value = self.finish_map_get_keys(
                                    &name,
                                    Some((output.variable, Vec::new())),
                                    Some(true),
                                    generation,
                                    span,
                                )?;
                                machine
                                    .push_value(Value::String(value))
                                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            }
                        } else {
                            let value = self.finish_map_get_keys(
                                &name,
                                None,
                                Some(true),
                                generation,
                                span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::MapGetKeysIndex {
                        name,
                        output,
                        generation,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            output.variable,
                            dimension,
                            output.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = output.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::MapGetKeysIndex {
                                    name,
                                    output,
                                    generation,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let value = self.finish_map_get_keys(
                                &name,
                                Some((output.variable, values)),
                                Some(true),
                                generation,
                                span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::DataTableSelectName { request } => {
                        let name = value.as_era_string();
                        let generation = self.capture_data_table_generation(&name);
                        if generation.is_none() {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        if let Some(filter) = request.filter {
                            machine.push(
                                filter,
                                ExpressionSink::DataTableSelectFilter {
                                    name,
                                    sort: request.sort,
                                    output: request.output,
                                    generation,
                                },
                            );
                        } else if let Some(sort) = request.sort {
                            machine.push(
                                sort,
                                ExpressionSink::DataTableSelectSort {
                                    name,
                                    filter: None,
                                    output: request.output,
                                    generation,
                                },
                            );
                        } else {
                            self.continue_data_table_select_output(
                                machine,
                                (name, generation),
                                None,
                                None,
                                request.output,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DataTableSelectFilter {
                        name,
                        sort,
                        output,
                        generation,
                    } => {
                        let filter_value = value.as_era_string();
                        let Some(filter_value) = filter_value.as_str() else {
                            return Err(self.fault(
                                "E_DT_FILTER",
                                "DataTable filter contains invalid UTF-16",
                                span,
                            ));
                        };
                        let filter = Some(filter_value.to_owned());
                        if let Some(sort) = sort {
                            machine.push(
                                sort,
                                ExpressionSink::DataTableSelectSort {
                                    name,
                                    filter,
                                    output,
                                    generation,
                                },
                            );
                        } else {
                            self.continue_data_table_select_output(
                                machine,
                                (name, generation),
                                filter,
                                None,
                                output,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::DataTableSelectSort {
                        name,
                        filter,
                        output,
                        generation,
                    } => {
                        let sort_value = value.as_era_string();
                        let Some(sort_value) = sort_value.as_str() else {
                            return Err(self.fault(
                                "E_DT_SORT",
                                "DataTable sort contains invalid UTF-16",
                                span,
                            ));
                        };
                        self.continue_data_table_select_output(
                            machine,
                            (name, generation),
                            filter,
                            Some(sort_value.to_owned()),
                            output,
                            span,
                        )?;
                    }
                    ExpressionSink::DataTableColumnNames { output } => {
                        let value = self.finish_data_table_column_names(
                            &value.as_era_string(),
                            output,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DataTableCellSetValue {
                        row_capture,
                        column,
                        expected_type,
                    } => {
                        if expected_type.is_some_and(|expected| match &value {
                            Value::Empty => false,
                            Value::Int(_) => expected != ValueType::Integer,
                            Value::Text(_) => expected != ValueType::String,
                        }) {
                            self.release_data_table_row_capture(row_capture);
                            machine
                                .push_value(Value::Int(-2))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        let value = match value {
                            Value::Empty => None,
                            Value::Int(value) => Some(DataValue::Int(value)),
                            Value::Text(value) => Some(DataValue::String(value)),
                        };
                        let result =
                            self.set_captured_data_table_cell(row_capture, &column, value.as_ref());
                        self.release_data_table_row_capture(row_capture);
                        result
                            .map_err(|error| self.data_table_fault("DT_CELL_SET", error, span))?;
                        machine
                            .push_value(Value::Int(1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DataTableRowWriteName { request } => {
                        let name = value.as_era_string();
                        let generation = self.capture_data_table_generation(&name);
                        if generation.is_none() {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else if let Some(id) = request.id {
                            machine.push(
                                id,
                                ExpressionSink::DataTableRowWriteId {
                                    name,
                                    columns: request.columns,
                                    values: request.values,
                                    count: request.count,
                                    generation,
                                },
                            );
                        } else {
                            machine.push(
                                Vec::<ExprOp>::new().into(),
                                ExpressionSink::DataTableRowWriteReserved {
                                    name,
                                    columns: request.columns,
                                    values: request.values,
                                    count: request.count,
                                    generation,
                                },
                            );
                            return Ok(ExpressionProgress::Suspended(
                                self.suspend_data_table_row_id(span),
                            ));
                        }
                    }
                    ExpressionSink::DataTableRowWriteReserved {
                        name,
                        columns,
                        values,
                        count,
                        generation,
                    } => {
                        machine.push(
                            count,
                            ExpressionSink::DataTableRowWriteCount {
                                set: false,
                                name,
                                id: None,
                                reserved_id: Some(value.as_int()),
                                columns,
                                values,
                                generation,
                                row_capture: None,
                            },
                        );
                    }
                    ExpressionSink::DataTableRowWriteId {
                        name,
                        columns,
                        values,
                        count,
                        generation,
                    } => {
                        let id = value.as_int();
                        if let Some(row_capture) =
                            self.capture_data_table_row(&name, generation, id, true, span)?
                        {
                            machine.push(
                                count,
                                ExpressionSink::DataTableRowWriteCount {
                                    set: true,
                                    name,
                                    id: Some(id),
                                    reserved_id: None,
                                    columns,
                                    values,
                                    generation,
                                    row_capture: Some(row_capture),
                                },
                            );
                        } else {
                            machine
                                .push_value(Value::Int(-2))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::DataTableRowWriteCount {
                        set,
                        name,
                        id,
                        reserved_id,
                        columns,
                        values,
                        generation,
                        row_capture,
                    } => {
                        let result = self.finish_data_table_row_write(
                            DataTableRowWriteInput {
                                set,
                                name,
                                id,
                                reserved_id,
                                columns,
                                values,
                                count: value.as_int(),
                                generation,
                                row_capture,
                            },
                            span,
                        )?;
                        let DataTableRowWriteResult::Value(value) = result;
                        machine
                            .push_value(Value::Int(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DataTableRowPairsName { request } => {
                        let name = value.as_era_string();
                        let generation = self.capture_data_table_generation(&name);
                        if generation.is_none() {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else if let Some(id) = request.id {
                            machine.push(
                                id,
                                ExpressionSink::DataTableRowPairsId {
                                    name,
                                    pairs: request.pairs,
                                    generation,
                                },
                            );
                        } else {
                            machine.push(
                                Vec::<ExprOp>::new().into(),
                                ExpressionSink::DataTableRowPairsReserved {
                                    name,
                                    pairs: request.pairs,
                                    generation,
                                },
                            );
                            return Ok(ExpressionProgress::Suspended(
                                self.suspend_data_table_row_id(span),
                            ));
                        }
                    }
                    ExpressionSink::DataTableRowPairsReserved {
                        name,
                        pairs,
                        generation,
                    } => {
                        if let Some(event) = self.continue_data_table_row_pairs(
                            machine,
                            DataTableRowPairsState {
                                set: false,
                                name,
                                generation,
                                id: Some(value.as_int()),
                                row_capture: None,
                                pairs,
                                next: 0,
                                values: Vec::new(),
                            },
                            span,
                        )? {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::DataTableRowPairsId {
                        name,
                        pairs,
                        generation,
                    } => {
                        let id = value.as_int();
                        if let Some(row_capture) =
                            self.capture_data_table_row(&name, generation, id, true, span)?
                        {
                            if let Some(event) = self.continue_data_table_row_pairs(
                                machine,
                                DataTableRowPairsState {
                                    set: true,
                                    name,
                                    generation,
                                    id: Some(id),
                                    row_capture: Some(row_capture),
                                    pairs,
                                    next: 0,
                                    values: Vec::new(),
                                },
                                span,
                            )? {
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                        } else {
                            machine
                                .push_value(Value::Int(-2))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::DataTableRowPairName { mut state } => {
                        let column = value.as_era_string();
                        let value = state.pairs[state.next].1.clone();
                        let value_type = value.as_ref().and_then(|code| {
                            brera_core::infer_expression_type(&self.program, code)
                        });
                        let expected_type = self.validate_data_table_row_column(
                            &state.name,
                            state.generation,
                            &column,
                            value_type,
                            if state.set {
                                "DT_ROW_SET"
                            } else {
                                "DT_ROW_ADD"
                            },
                            span,
                        )?;
                        if let Some(value) = value {
                            machine.push(
                                value,
                                ExpressionSink::DataTableRowPairValue {
                                    state,
                                    column,
                                    expected_type: Some(expected_type),
                                },
                            );
                        } else {
                            self.push_data_table_row_pair(&mut state, column, None, span)?;
                            if let Some(event) =
                                self.continue_data_table_row_pairs(machine, state, span)?
                            {
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                        }
                    }
                    ExpressionSink::DataTableRowPairValue {
                        mut state,
                        column,
                        expected_type,
                    } => {
                        if expected_type.is_some_and(|expected| match &value {
                            Value::Empty => false,
                            Value::Int(_) => expected != ValueType::Integer,
                            Value::Text(_) => expected != ValueType::String,
                        }) {
                            return Err(self.data_table_fault(
                                if state.set {
                                    "DT_ROW_SET"
                                } else {
                                    "DT_ROW_ADD"
                                },
                                DataTableError::Type,
                                span,
                            ));
                        }
                        let value = match value {
                            Value::Empty => None,
                            Value::Int(value) => Some(DataValue::Int(value)),
                            Value::Text(value) => Some(DataValue::String(value.clone())),
                        };
                        self.push_data_table_row_pair(&mut state, column, value, span)?;
                        if let Some(event) =
                            self.continue_data_table_row_pairs(machine, state, span)?
                        {
                            return Ok(ExpressionProgress::Suspended(event));
                        }
                    }
                    ExpressionSink::DataTableRowRemoveName {
                        ids,
                        count,
                        generation: _,
                    } => {
                        let name = value.as_era_string();
                        let generation = self.capture_data_table_generation(&name);
                        if generation.is_none() {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else {
                            machine.push(
                                count,
                                ExpressionSink::DataTableRowRemoveCount {
                                    name,
                                    ids,
                                    generation,
                                },
                            );
                        }
                    }
                    ExpressionSink::DataTableRowRemoveCount {
                        name,
                        ids,
                        generation,
                    } => {
                        let value = self.finish_data_table_row_remove_with_generation(
                            &name,
                            ids,
                            value.as_int(),
                            generation,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(value))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::DataTableToXmlName {
                        schema_output,
                        generation,
                    } => {
                        let table_name = value.as_era_string();
                        let Some(generation) =
                            generation.or_else(|| self.capture_data_table_generation(&table_name))
                        else {
                            machine
                                .push_value(Value::String(EraString::new()))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        };
                        if let Some(target) = schema_output
                            .as_ref()
                            .filter(|target| !target.indices.is_empty())
                        {
                            machine.push(
                                target.indices[0].clone(),
                                ExpressionSink::DataTableToXmlIndex {
                                    name: table_name,
                                    target: schema_output.expect("borrowed target exists"),
                                    generation: Some(generation),
                                    next: 1,
                                    values: Vec::new(),
                                },
                            );
                        } else {
                            let value = self.finish_data_table_to_xml_with_generation(
                                &table_name,
                                schema_output,
                                Vec::new(),
                                Some(generation),
                                span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::DataTableToXmlIndex {
                        name,
                        target,
                        next,
                        mut values,
                        generation,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::DataTableToXmlIndex {
                                    name,
                                    target,
                                    next: next + 1,
                                    values,
                                    generation,
                                },
                            );
                        } else {
                            let value = self.finish_data_table_to_xml_with_generation(
                                &name,
                                Some(target),
                                values,
                                generation,
                                span,
                            )?;
                            machine
                                .push_value(Value::String(value))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::XmlGetSource { mut request } => {
                        let stored = request.by_name || matches!(value, Value::Int(_));
                        if stored && !self.data.xml_documents.contains_key(&value.as_era_string()) {
                            machine
                                .push_value(Value::Int(-1))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else {
                            self.preflight_xml_source(request.by_name, &value, "XML_GET", span)?;
                            if stored {
                                let name = value.as_era_string();
                                request.source_identity = self.xml_current_identity(&name);
                            }
                            machine.push(
                                request.path,
                                ExpressionSink::XmlGetPath {
                                    by_name: request.by_name,
                                    source: value,
                                    output_argument: request.output_argument,
                                    output_variable: request.output_variable,
                                    output_style: request.output_style,
                                    source_identity: request.source_identity.take(),
                                },
                            );
                        }
                    }
                    ExpressionSink::XmlGetPath {
                        by_name,
                        source,
                        output_argument,
                        output_variable,
                        output_style,
                        source_identity,
                    } => {
                        let path = strict_xml_text(&value)
                            .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                        self.preflight_xml_path(
                            by_name,
                            &source,
                            source_identity.as_ref(),
                            &path,
                            "XML_GET",
                            span,
                        )?;
                        let selection =
                            if output_argument.as_ref().is_some_and(xml_operand_may_mutate)
                                || output_style.as_ref().is_some_and(xml_operand_may_mutate)
                            {
                                self.capture_xpath_prefix(
                                    by_name,
                                    &source,
                                    source_identity.as_ref(),
                                    &path,
                                    span,
                                )?
                            } else {
                                None
                            };
                        let output = output_variable.filter(|variable| {
                            self.program
                                .variable_layouts
                                .get(*variable as usize)
                                .is_some_and(|layout| layout.value_type == ValueType::String)
                        });
                        if output.is_some() {
                            self.continue_xml_get_style(
                                machine,
                                by_name,
                                source,
                                path,
                                output,
                                true,
                                output_style,
                                source_identity,
                                selection,
                                span,
                            )?;
                        } else if let Some(output_argument) = output_argument {
                            if let Some(output_style) = output_style {
                                machine.push(
                                    output_style,
                                    ExpressionSink::XmlGetStyleBeforeOutput {
                                        by_name,
                                        source,
                                        path,
                                        output_argument,
                                        source_identity,
                                        selection,
                                    },
                                );
                            } else {
                                machine.push(
                                    output_argument,
                                    ExpressionSink::XmlGetOutput {
                                        by_name,
                                        source,
                                        path,
                                        output_style: None,
                                        source_identity,
                                        selection,
                                    },
                                );
                            }
                        } else {
                            self.continue_xml_get_style(
                                machine,
                                by_name,
                                source,
                                path,
                                None,
                                false,
                                output_style,
                                source_identity,
                                selection,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::XmlGetOutput {
                        by_name,
                        source,
                        path,
                        output_style,
                        source_identity,
                        selection,
                    } => {
                        self.continue_xml_get_style(
                            machine,
                            by_name,
                            source,
                            path,
                            None,
                            value.as_int() != 0,
                            output_style,
                            source_identity,
                            selection,
                            span,
                        )?;
                    }
                    ExpressionSink::XmlGetStyleBeforeOutput {
                        by_name,
                        source,
                        path,
                        output_argument,
                        source_identity,
                        selection,
                    } => {
                        machine.push(
                            output_argument,
                            ExpressionSink::XmlGetOutputAfterStyle {
                                by_name,
                                source,
                                path,
                                output_style: value.as_int(),
                                source_identity,
                                selection,
                            },
                        );
                    }
                    ExpressionSink::XmlGetOutputAfterStyle {
                        by_name,
                        source,
                        path,
                        output_style,
                        source_identity,
                        selection,
                    } => {
                        let count = self.finish_xml_get(
                            by_name,
                            source,
                            &path,
                            None,
                            value.as_int() != 0,
                            output_style,
                            source_identity,
                            selection,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(count))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::XmlGetStyle {
                        by_name,
                        source,
                        path,
                        output,
                        do_output,
                        source_identity,
                        selection,
                    } => {
                        let count = self.finish_xml_get(
                            by_name,
                            source,
                            &path,
                            output,
                            do_output,
                            value.as_int(),
                            source_identity,
                            selection,
                            span,
                        )?;
                        machine
                            .push_value(Value::Int(count))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                    ExpressionSink::XmlMutationSource { request } => {
                        self.continue_xml_mutation_source(machine, request, value, span)?;
                    }
                    ExpressionSink::XmlWriteback {
                        target,
                        next,
                        mut values,
                        updated,
                        count,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::XmlWriteback {
                                    target,
                                    next: next + 1,
                                    values,
                                    updated,
                                    count,
                                },
                            );
                        } else {
                            self.set_checked(
                                target.variable,
                                values,
                                Value::String(updated),
                                span,
                            )?;
                            machine
                                .push_value(Value::Int(count))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                    ExpressionSink::XmlMutationSourceIndex {
                        mut request,
                        target,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::XmlMutationSourceIndex {
                                    request,
                                    target,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let variable = self.resolve_reference_checked(target.variable, span)?;
                            let source = self.get_checked(variable, &values, span)?;
                            request.set_source_location(VariableLocation {
                                variable,
                                indices: values,
                            });
                            self.continue_xml_mutation_source(machine, request, source, span)?;
                        }
                    }
                    ExpressionSink::XmlAddSource { request } => {
                        self.start_xml_add_source(machine, request, XmlAddState::default(), span)?;
                    }
                    ExpressionSink::XmlAddSourceIndex {
                        request,
                        state,
                        target,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::XmlAddSourceIndex {
                                    request,
                                    state,
                                    target,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let variable = self.resolve_reference_checked(target.variable, span)?;
                            let source = self.get_checked(variable, &values, span)?;
                            let mut request = request;
                            request.source_location = Some(VariableLocation {
                                variable,
                                indices: values,
                            });
                            self.continue_xml_add_ordered(
                                machine, request, state, 1, source, span,
                            )?;
                        }
                    }
                    ExpressionSink::XmlReplaceSource { request } => {
                        self.start_xml_replace_source(
                            machine,
                            request,
                            XmlReplaceState::default(),
                            span,
                        )?;
                    }
                    ExpressionSink::XmlReplaceSourceIndex {
                        request,
                        state,
                        target,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::XmlReplaceSourceIndex {
                                    request,
                                    state,
                                    target,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let variable = self.resolve_reference_checked(target.variable, span)?;
                            let source = self.get_checked(variable, &values, span)?;
                            let mut request = request;
                            request.source_location = Some(VariableLocation {
                                variable,
                                indices: values,
                            });
                            self.continue_xml_replace_ordered(
                                machine, request, state, 1, source, span,
                            )?;
                        }
                    }
                    ExpressionSink::XmlSetPath {
                        mut request,
                        source,
                    } => {
                        let path = strict_xml_text(&value)
                            .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                        self.preflight_xml_path(
                            request.by_name,
                            &source,
                            request.source_identity.as_ref(),
                            &path,
                            "XML_SET",
                            span,
                        )?;
                        if xml_operand_may_mutate(&request.value)
                            || request.set_all.as_ref().is_some_and(xml_operand_may_mutate)
                            || request.style.as_ref().is_some_and(xml_operand_may_mutate)
                        {
                            request.selection = self.capture_xpath_prefix(
                                request.by_name,
                                &source,
                                request.source_identity.as_ref(),
                                &path,
                                span,
                            )?;
                        }
                        if let Some(set_all) = request.set_all.clone() {
                            machine.push(
                                set_all,
                                ExpressionSink::XmlSetAllBeforeValue {
                                    request,
                                    source,
                                    path,
                                },
                            );
                        } else if let Some(style) = request.style.clone() {
                            machine.push(
                                style,
                                ExpressionSink::XmlSetStyleBeforeValue {
                                    request,
                                    source,
                                    path,
                                    set_all: false,
                                },
                            );
                        } else {
                            machine.push(
                                request.value.clone(),
                                ExpressionSink::XmlSetFinish {
                                    request,
                                    source,
                                    path,
                                    set_all: false,
                                    style: 0,
                                },
                            );
                        }
                    }
                    ExpressionSink::XmlSetAllBeforeValue {
                        request,
                        source,
                        path,
                    } => {
                        let set_all = value.as_int() != 0;
                        if let Some(style) = request.style.clone() {
                            machine.push(
                                style,
                                ExpressionSink::XmlSetStyleBeforeValue {
                                    request,
                                    source,
                                    path,
                                    set_all,
                                },
                            );
                        } else {
                            machine.push(
                                request.value.clone(),
                                ExpressionSink::XmlSetFinish {
                                    request,
                                    source,
                                    path,
                                    set_all,
                                    style: 0,
                                },
                            );
                        }
                    }
                    ExpressionSink::XmlSetStyleBeforeValue {
                        request,
                        source,
                        path,
                        set_all,
                    } => {
                        machine.push(
                            request.value.clone(),
                            ExpressionSink::XmlSetFinish {
                                request,
                                source,
                                path,
                                set_all,
                                style: value.as_int(),
                            },
                        );
                    }
                    ExpressionSink::XmlSetFinish {
                        request,
                        source,
                        path,
                        set_all,
                        style,
                    } => {
                        let set_value = strict_xml_text(&value)
                            .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
                        let outcome = self.finish_xml_set(
                            request.by_name,
                            request.source_location,
                            request.source_target,
                            source,
                            request.source_identity,
                            &path,
                            &set_value,
                            set_all,
                            style,
                            request.selection,
                            span,
                        )?;
                        self.complete_xml_mutation(machine, outcome, span)?;
                    }
                    ExpressionSink::XmlSetValue {
                        request,
                        source,
                        path,
                    } => {
                        let set_value = strict_xml_text(&value)
                            .map_err(|message| self.fault("E_XML_PARSE", message, span))?;
                        if let Some(set_all) = request.set_all {
                            machine.push(
                                set_all,
                                ExpressionSink::XmlSetAll {
                                    by_name: request.by_name,
                                    source_location: request.source_location,
                                    source,
                                    path,
                                    value: set_value,
                                    style: request.style,
                                    source_identity: request.source_identity,
                                },
                            );
                        } else {
                            self.continue_xml_set_style(
                                machine,
                                request.by_name,
                                request.source_location,
                                source,
                                request.source_identity,
                                path,
                                set_value,
                                false,
                                request.style,
                                span,
                            )?;
                        }
                    }
                    ExpressionSink::XmlSetAll {
                        by_name,
                        source_location,
                        source,
                        path,
                        value: set_value,
                        style,
                        source_identity,
                    } => self.continue_xml_set_style(
                        machine,
                        by_name,
                        source_location,
                        source,
                        source_identity,
                        path,
                        set_value,
                        value.as_int() != 0,
                        style,
                        span,
                    )?,
                    ExpressionSink::XmlSetStyle {
                        by_name,
                        source_location,
                        source,
                        path,
                        value: set_value,
                        set_all,
                        source_identity,
                    } => {
                        let outcome = self.finish_xml_set(
                            by_name,
                            source_location,
                            None,
                            source,
                            source_identity,
                            &path,
                            &set_value,
                            set_all,
                            value.as_int(),
                            None,
                            span,
                        )?;
                        self.complete_xml_mutation(machine, outcome, span)?;
                    }
                    ExpressionSink::XmlRemovePath {
                        mut request,
                        source,
                    } => {
                        let path = strict_xml_text(&value)
                            .map_err(|message| self.fault("E_XML_XPATH", message, span))?;
                        request.selection = Some(self.capture_xml_selection(
                            request.by_name,
                            &source,
                            request.source_identity.as_ref(),
                            &path,
                            span,
                        )?);
                        if request
                            .selection
                            .as_ref()
                            .is_some_and(|selection| selection.nodes.is_empty())
                        {
                            machine
                                .push_value(Value::Int(0))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        } else if let Some(set_all) = request.set_all.clone() {
                            machine.push(
                                set_all,
                                ExpressionSink::XmlRemoveAll {
                                    request,
                                    source,
                                    path,
                                },
                            );
                        } else {
                            let outcome =
                                self.finish_xml_remove(request, source, &path, false, span)?;
                            self.complete_xml_mutation(machine, outcome, span)?;
                        }
                    }
                    ExpressionSink::XmlRemoveAll {
                        request,
                        source,
                        path,
                    } => {
                        let outcome = self.finish_xml_remove(
                            request,
                            source,
                            &path,
                            value.as_int() != 0,
                            span,
                        )?;
                        self.complete_xml_mutation(machine, outcome, span)?;
                    }
                    ExpressionSink::XmlAdd {
                        request,
                        state,
                        stage,
                    } => {
                        self.continue_xml_add(machine, request, state, stage, value, span)?;
                    }
                    ExpressionSink::XmlReplace {
                        request,
                        state,
                        stage,
                    } => {
                        self.continue_xml_replace(machine, request, state, stage, value, span)?;
                    }
                    ExpressionSink::XmlAddOrdered {
                        request,
                        state,
                        stage,
                    } => {
                        self.continue_xml_add_ordered(machine, request, state, stage, value, span)?;
                    }
                    ExpressionSink::XmlReplaceOrdered {
                        request,
                        state,
                        stage,
                    } => {
                        self.continue_xml_replace_ordered(
                            machine, request, state, stage, value, span,
                        )?;
                    }
                    ExpressionSink::RegexMatchSource { request } => machine.push(
                        request.pattern,
                        ExpressionSink::RegexMatchPattern {
                            source: value.as_era_string(),
                            output: request.output,
                            group_count: request.group_count,
                            matches: request.matches,
                        },
                    ),
                    ExpressionSink::RegexMatchPattern {
                        source,
                        output,
                        group_count,
                        matches,
                    } => {
                        let pattern = value.as_era_string();
                        if let Some(output) = output {
                            if let [ExprOp::Int(flag)] = output.as_slice() {
                                let result = self.prepare_regex_match(
                                    &source,
                                    &pattern,
                                    *flag != 0,
                                    group_count,
                                    matches,
                                    span,
                                )?;
                                self.continue_regex_match_outputs(machine, result, span)?;
                            } else {
                                let counted = self
                                    .prepare_regex_match(
                                        &source, &pattern, false, None, None, span,
                                    )?
                                    .count;
                                machine.push(
                                    output,
                                    ExpressionSink::RegexMatchOutput {
                                        source,
                                        pattern,
                                        counted: Some(counted),
                                        group_count,
                                        matches,
                                    },
                                );
                            }
                        } else {
                            let result = self.prepare_regex_match(
                                &source,
                                &pattern,
                                false,
                                group_count,
                                matches,
                                span,
                            )?;
                            self.continue_regex_match_outputs(machine, result, span)?;
                        }
                    }
                    ExpressionSink::RegexMatchOutput {
                        source,
                        pattern,
                        counted,
                        group_count,
                        matches,
                    } => {
                        if value.as_int() == 0
                            && group_count.is_none()
                            && matches.is_none()
                            && let Some(count) = counted
                        {
                            machine
                                .push_value(Value::Int(count))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                            continue;
                        }
                        let result = self.prepare_regex_match(
                            &source,
                            &pattern,
                            value.as_int() != 0,
                            group_count,
                            matches,
                            span,
                        )?;
                        self.continue_regex_match_outputs(machine, result, span)?;
                    }
                    ExpressionSink::RegexMatchGroupIndex {
                        result,
                        target,
                        next,
                        mut values,
                    } => {
                        let dimension = values.len();
                        values.push(self.variable_index(
                            target.variable,
                            dimension,
                            target.indices.len(),
                            value,
                            span,
                        )?);
                        if let Some(index) = target.indices.get(next).cloned() {
                            machine.push(
                                index,
                                ExpressionSink::RegexMatchGroupIndex {
                                    result,
                                    target,
                                    next: next + 1,
                                    values,
                                },
                            );
                        } else {
                            let count = self.finish_regex_match_outputs(result, values, span)?;
                            machine
                                .push_value(Value::Int(count))
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                        }
                    }
                }
                continue;
            }

            let (op, translation) = {
                let frame = machine.frames.last_mut().expect("checked expression frame");
                let op = std::mem::replace(&mut frame.code[frame.pc], ExprOp::Int(0));
                frame.pc += 1;
                (op, frame.translation)
            };
            match op {
                ExprOp::Int(value) => machine
                    .push_value(Value::Int(value))
                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                ExprOp::String(id) => machine
                    .push_value(Value::String(
                        self.dynamic_strings.get(id).unwrap_or_default().to_owned(),
                    ))
                    .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                ExprOp::LiteralString(id) => {
                    let value =
                        Value::String(self.dynamic_strings.get(id).unwrap_or_default().to_owned());
                    let value =
                        self.translate_read(value, translation.table, translation.try_translate);
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::Utf16String(id) => {
                    let units = self
                        .dynamic_strings
                        .get(id)
                        .and_then(brera_core::__internal::utf16_string_units)
                        .ok_or_else(|| self.fault("E_EXPR_STATE", "invalid UTF-16 string", span))?;
                    let value = Value::Text(brera_core::EraString::Utf16(units.collect()));
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::Load(variable) => {
                    let value = self.get_checked(variable, &[], span)?;
                    let table = if translation.all_reads {
                        Some(brera_core::TranslationTable::All)
                    } else {
                        self.translation_table_for_variable(variable)
                    };
                    let value = match table {
                        Some(table) => self.translate_read(value, table, translation.try_translate),
                        None => value,
                    };
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::LoadIndexed(expression) => {
                    let IndexedExpr { variable, indices } = *expression;
                    if let Some(direct) = self.simple_indices(&indices) {
                        let value = self.get_checked(variable, &direct, span)?;
                        let table = if translation.all_reads {
                            Some(brera_core::TranslationTable::All)
                        } else {
                            self.translation_table_for_variable(variable)
                        };
                        let value = match table {
                            Some(table) => {
                                self.translate_read(value, table, translation.try_translate)
                            }
                            None => value,
                        };
                        machine
                            .push_value(value)
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    } else {
                        machine.push(
                            indices[0].clone(),
                            ExpressionSink::IndexedArgument {
                                variable,
                                indices,
                                next: 1,
                                values: Vec::new(),
                            },
                        );
                    }
                }
                ExprOp::Mutate(expression) => {
                    let MutateExpr {
                        target,
                        delta,
                        postfix,
                    } = *expression;
                    if let Some(index) = target.indices.first().cloned() {
                        machine.push(
                            index,
                            ExpressionSink::MutateIndex {
                                target,
                                delta,
                                postfix,
                                next: 1,
                                values: Vec::new(),
                            },
                        );
                    } else {
                        self.finish_expression_mutation(
                            machine,
                            target.variable,
                            Vec::new(),
                            delta,
                            postfix,
                            span,
                        )?;
                    }
                }
                ExprOp::Builtin(expression) => {
                    let BuiltinExpr { builtin, arguments } = *expression;
                    let order = BuiltinArgumentOrder::for_builtin(builtin);
                    if let Some(argument_index) = order.source_index(0, arguments.len()) {
                        let argument = arguments[argument_index].clone();
                        let mut argument_translation = translation;
                        if matches!(builtin, builtin_id::STRLENS | builtin_id::STRLENSU) {
                            argument_translation.table = brera_core::TranslationTable::All;
                            argument_translation.try_translate = true;
                            argument_translation.all_reads = true;
                        }
                        machine.push_with_translation(
                            argument,
                            ExpressionSink::BuiltinArgument {
                                builtin,
                                arguments,
                                next: 1,
                                values: Vec::new(),
                                order,
                                map_set_generation: None,
                                data_table_generation: None,
                                sprite_identity: None,
                                selected_sprite_identity: None,
                            },
                            argument_translation,
                        );
                    } else {
                        match self.eval_machine_builtin(builtin, &[], span) {
                            Ok(value) => machine
                                .push_value(value)
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                            Err(event @ VmEvent::HostRequest { .. }) => {
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                            Err(event) => return Err(event),
                        }
                    }
                }
                ExprOp::BuiltinColorMatrix(expression) => {
                    let BuiltinColorMatrixExpr {
                        builtin,
                        arguments,
                        matrix,
                    } = *expression;
                    let argument_count = arguments.len();
                    let mut expressions = arguments;
                    expressions.extend(matrix.indices);
                    if let Some(expression) = expressions.first().cloned() {
                        machine.push(
                            expression,
                            ExpressionSink::BuiltinColorMatrix {
                                builtin,
                                expressions,
                                argument_count,
                                matrix: matrix.variable,
                                next: 1,
                                values: Vec::new(),
                                sprite_identity: None,
                            },
                        );
                    } else {
                        let (error, name) = if builtin == builtin_id::GDRAWSPRITE {
                            ("E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE")
                        } else {
                            ("E_GDRAWG_COLOR_MATRIX", "GDRAWG")
                        };
                        let values = self.color_matrix_values(
                            matrix.variable,
                            Vec::new(),
                            error,
                            name,
                            span,
                        )?;
                        match self.eval_machine_builtin(builtin, &values, span) {
                            Ok(value) => machine
                                .push_value(value)
                                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?,
                            Err(event @ VmEvent::HostRequest { .. }) => {
                                return Ok(ExpressionProgress::Suspended(event));
                            }
                            Err(event) => return Err(event),
                        }
                    }
                }
                ExprOp::Function(expression) => {
                    if let Some(progress) =
                        self.prepare_expression_call(machine, &expression, span)?
                    {
                        return Ok(progress);
                    }
                }
                ExprOp::GetNum(expression) => {
                    let GetNumExpr {
                        variable,
                        key,
                        dimension,
                    } = *expression;
                    if let Some(dimension) = dimension {
                        machine.push(
                            dimension,
                            ExpressionSink::GetNumDimensionFirst { variable, key },
                        );
                    } else {
                        machine.push(
                            key,
                            ExpressionSink::GetNumKey {
                                variable,
                                dimension: None,
                            },
                        );
                    }
                }
                ExprOp::Format(expression) => {
                    let FormatExpr {
                        value,
                        width,
                        left,
                        translate_all,
                        numeric,
                    } = *expression;
                    machine.push(
                        value,
                        ExpressionSink::FormatValue {
                            width,
                            left,
                            translate_all,
                            numeric,
                        },
                    );
                }
                ExprOp::TranslateAll { explicit_width } => {
                    let Some(value) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing translated string", span));
                    };
                    let exact = translation.try_translate || explicit_width;
                    let value = self.translate_all_for_form(
                        value,
                        exact,
                        exact && !translation.suppress_all_fallback,
                    );
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::ArrayMultiSort(arrays) => {
                    let value = self.array_multi_sort(&arrays, span)?;
                    machine
                        .push_value(Value::Int(value))
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::ArrayMultiSortEx(expression) => {
                    let ArrayMultiSortExExpr {
                        key,
                        key_variable,
                        arrays,
                        ascending,
                        fixed_length,
                    } = *expression;
                    let request = ArrayMultiSortExRequest {
                        key,
                        key_variable,
                        arrays,
                        fixed_length,
                    };
                    if let Some(ascending) = ascending {
                        machine.push(
                            ascending,
                            ExpressionSink::ArrayMultiSortExAscending { request },
                        );
                    } else {
                        self.continue_array_multi_sort_ex_fixed(machine, request, true, span)?;
                    }
                }
                ExprOp::ArrayAggregate(expression) => {
                    let ArrayAggregateExpr {
                        operation,
                        target,
                        start,
                        end,
                        across_characters,
                    } = *expression;
                    self.start_array_aggregate(
                        machine,
                        ArrayAggregateInput {
                            operation,
                            target,
                            start,
                            end,
                            across_characters,
                        },
                        span,
                    )?
                }
                ExprOp::ArrayCount(expression) => {
                    let ArrayCountExpr {
                        predicate,
                        target,
                        value,
                        upper,
                        start,
                        end,
                        across_characters,
                    } = *expression;
                    self.start_array_count(
                        machine,
                        ArrayCountInput {
                            predicate,
                            target,
                            value,
                            upper,
                            start,
                            end,
                            across_characters,
                        },
                        span,
                    )?
                }
                ExprOp::CharacterFind(expression) => {
                    let CharacterFindExpr {
                        target,
                        value,
                        start,
                        end,
                        last,
                    } = *expression;
                    self.start_character_find(
                        machine,
                        CharacterFindInput {
                            target,
                            value,
                            start,
                            end,
                            last,
                        },
                        span,
                    )?
                }
                ExprOp::ArrayFind(expression) => {
                    self.start_array_find(machine, *expression, span)?
                }
                ExprOp::StringJoin(expression) => {
                    let StringJoinExpr {
                        target,
                        delimiter,
                        start,
                        count,
                    } = *expression;
                    self.start_string_join(machine, target, delimiter, start, count, span)?
                }
                ExprOp::MapGetKeys(expression) => {
                    let MapGetKeysExpr {
                        name,
                        output,
                        do_output,
                    } = *expression;
                    machine.push(
                        name.clone(),
                        ExpressionSink::MapGetKeysName {
                            request: MapGetKeysRequest { output, do_output },
                        },
                    )
                }
                ExprOp::DataTableSelect(expression) => {
                    let DataTableSelectExpr {
                        name,
                        filter,
                        sort,
                        output,
                    } = *expression;
                    machine.push(
                        name.clone(),
                        ExpressionSink::DataTableSelectName {
                            request: DataTableSelectRequest {
                                filter,
                                sort,
                                output,
                            },
                        },
                    )
                }
                ExprOp::DataTableColumnNames(expression) => {
                    let DataTableColumnNamesExpr { name, output } = *expression;
                    machine.push(name, ExpressionSink::DataTableColumnNames { output })
                }
                ExprOp::DataTableRowWrite(expression) => {
                    let DataTableRowWriteExpr {
                        set,
                        name,
                        id,
                        columns,
                        values,
                        count,
                    } = *expression;
                    machine.push(
                        name,
                        ExpressionSink::DataTableRowWriteName {
                            request: DataTableRowWriteRequest {
                                set,
                                id,
                                columns,
                                values,
                                count,
                            },
                        },
                    )
                }
                ExprOp::DataTableRowPairs(expression) => {
                    let DataTableRowPairsExpr {
                        set: _,
                        name,
                        id,
                        pairs,
                    } = *expression;
                    machine.push(
                        name,
                        ExpressionSink::DataTableRowPairsName {
                            request: DataTableRowPairsRequest { id, pairs },
                        },
                    )
                }
                ExprOp::DataTableRowRemove(expression) => {
                    let DataTableRowRemoveExpr { name, ids, count } = *expression;
                    machine.push(
                        name,
                        ExpressionSink::DataTableRowRemoveName {
                            ids,
                            count,
                            generation: None,
                        },
                    )
                }
                ExprOp::DataTableToXml(expression) => {
                    let DataTableToXmlExpr {
                        name,
                        schema_output,
                    } = *expression;
                    machine.push(
                        name,
                        ExpressionSink::DataTableToXmlName {
                            schema_output,
                            generation: None,
                        },
                    )
                }
                ExprOp::XmlGet(value) => {
                    let XmlGetExpr {
                        by_name,
                        source,
                        path,
                        output_argument,
                        output_variable,
                        output_style,
                    } = *value;
                    machine.push(
                        source,
                        ExpressionSink::XmlGetSource {
                            request: XmlGetRequest {
                                by_name,
                                path,
                                output_argument,
                                output_variable,
                                output_style,
                                source_identity: None,
                            },
                        },
                    )
                }
                ExprOp::XmlSet(value) => {
                    let XmlSetExpr {
                        by_name,
                        source,
                        source_target,
                        path,
                        value,
                        set_all,
                        style,
                    } = *value;
                    self.start_xml_mutation_source(
                        machine,
                        source,
                        XmlMutationRequest::Set(XmlSetRequest {
                            by_name,
                            source_target,
                            source_location: None,
                            path,
                            value,
                            set_all,
                            style,
                            source_identity: None,
                            selection: None,
                        }),
                        span,
                    )?
                }
                ExprOp::XmlRemove(value) => {
                    let XmlRemoveExpr {
                        by_name,
                        attribute,
                        source,
                        source_target,
                        path,
                        set_all,
                    } = *value;
                    self.start_xml_mutation_source(
                        machine,
                        source,
                        XmlMutationRequest::Remove(XmlRemoveRequest {
                            by_name,
                            attribute,
                            source_target,
                            source_location: None,
                            path,
                            set_all,
                            source_identity: None,
                            selection: None,
                        }),
                        span,
                    )?
                }
                ExprOp::XmlAdd(value) => {
                    let XmlAddExpr {
                        by_name,
                        attribute,
                        source,
                        source_target,
                        path,
                        payload,
                        attribute_value,
                        method,
                        set_all,
                    } = *value;
                    self.start_xml_mutation_source(
                        machine,
                        source,
                        XmlMutationRequest::Add(XmlAddRequest {
                            by_name,
                            attribute,
                            source_target,
                            source_location: None,
                            path,
                            payload,
                            attribute_value,
                            method,
                            set_all,
                            source: None,
                            source_identity: None,
                        }),
                        span,
                    )?
                }
                ExprOp::XmlReplace(value) => {
                    let XmlReplaceExpr {
                        by_name,
                        whole_document,
                        source,
                        source_target,
                        path,
                        replacement,
                        set_all,
                    } = *value;
                    self.start_xml_mutation_source(
                        machine,
                        source,
                        XmlMutationRequest::Replace(XmlReplaceRequest {
                            by_name,
                            whole_document,
                            source_target,
                            source_location: None,
                            path,
                            replacement,
                            set_all,
                            source: None,
                            source_identity: None,
                        }),
                        span,
                    )?
                }
                ExprOp::Replace(expression) => {
                    let ReplaceExpr {
                        source,
                        pattern,
                        replacement,
                        replacement_variable,
                        mode,
                    } = *expression;
                    machine.push(
                        source,
                        ExpressionSink::ReplaceSource {
                            request: ReplaceRequest {
                                pattern,
                                replacement,
                                replacement_variable,
                                mode,
                            },
                        },
                    )
                }
                ExprOp::RegexMatch(expression) => {
                    let RegexMatchExpr {
                        source,
                        pattern,
                        output,
                        group_count,
                        matches,
                    } = *expression;
                    machine.push(
                        source,
                        ExpressionSink::RegexMatchSource {
                            request: RegexMatchRequest {
                                pattern,
                                output,
                                group_count,
                                matches,
                            },
                        },
                    )
                }
                ExprOp::DynamicVariable(expression) => {
                    let DynamicVariableExpr {
                        operation,
                        name,
                        value,
                    } = *expression;
                    machine.push(
                        name.clone(),
                        ExpressionSink::DynamicVariableName {
                            operation,
                            value,
                            name: name.clone(),
                        },
                    )
                }
                ExprOp::DynamicVarSet(expression) => {
                    let DynamicVarSetExpr {
                        name,
                        value,
                        set_all_dimensions,
                        start,
                        end,
                    } = *expression;
                    machine.push(
                        name.clone(),
                        ExpressionSink::DynamicVarSetName {
                            input: DynamicVarSetInput {
                                value,
                                set_all_dimensions,
                                start,
                                end,
                            },
                            name: name.clone(),
                        },
                    )
                }
                ExprOp::DynamicMethod(expression) => {
                    let DynamicMethodExpr {
                        string_result,
                        name,
                        fallback,
                        arguments,
                    } = *expression;
                    machine.push(
                        name,
                        ExpressionSink::DynamicMethodName {
                            string_result,
                            fallback,
                            arguments,
                        },
                    )
                }
                ExprOp::EnumerateNames(expression) => {
                    let EnumerateNamesExpr {
                        registry,
                        operation,
                        keyword,
                        output,
                    } = *expression;
                    machine.push(
                        keyword,
                        ExpressionSink::EnumerateKeyword {
                            registry,
                            operation,
                            output,
                        },
                    )
                }
                ExprOp::EnumerateFiles(expression) => {
                    let EnumerateFilesExpr {
                        directory,
                        pattern,
                        recursive,
                        output,
                    } = *expression;
                    machine.push(
                        directory,
                        ExpressionSink::EnumFilesDirectory {
                            pattern,
                            recursive,
                            output: output.map(|output| output.variable),
                        },
                    )
                }
                ExprOp::LogicalAnd(right) => {
                    let Some(left) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing left operand", span));
                    };
                    if left.truthy() {
                        machine.push(*right, ExpressionSink::Truthy);
                    } else {
                        machine
                            .push_value(Value::Int(0))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    }
                }
                ExprOp::LogicalOr(right) => {
                    let Some(left) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing left operand", span));
                    };
                    if left.truthy() {
                        machine
                            .push_value(Value::Int(1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    } else {
                        machine.push(*right, ExpressionSink::Truthy);
                    }
                }
                ExprOp::LogicalNand(right) => {
                    let Some(left) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing NAND operand", span));
                    };
                    if !left.truthy() {
                        machine
                            .push_value(Value::Int(1))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    } else {
                        machine.push(*right, ExpressionSink::Falsy);
                    }
                }
                ExprOp::LogicalNor(right) => {
                    let Some(left) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing NOR operand", span));
                    };
                    if left.truthy() {
                        machine
                            .push_value(Value::Int(0))
                            .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                    } else {
                        machine.push(*right, ExpressionSink::Falsy);
                    }
                }
                ExprOp::Ternary(expression) => {
                    let TernaryExpr { yes, no } = *expression;
                    let Some(condition) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing ternary condition", span));
                    };
                    machine.push(
                        if condition.truthy() { yes } else { no },
                        ExpressionSink::Push,
                    );
                }
                ExprOp::BinaryRightFirst(expression) => {
                    let frame = machine.frames.last_mut().expect("checked expression frame");
                    let Some(right) = frame.stack.pop() else {
                        return Err(self.fault("E_EXPR_STACK", "missing right operand", span));
                    };
                    let operation = expression.operation;
                    if !matches!(operation, BinaryOp::Div | BinaryOp::Rem) {
                        return Err(self.fault(
                            "E_EXPR_STATE",
                            "invalid right-first binary operation",
                            span,
                        ));
                    }
                    if right.as_int() == 0 {
                        let message = match operation {
                            BinaryOp::Div => "division by zero",
                            BinaryOp::Rem => "remainder by zero",
                            _ => unreachable!("right-first operation was prevalidated"),
                        };
                        return Err(self.fault("E_DIV_ZERO", message, span));
                    }
                    machine.push(
                        expression.left,
                        ExpressionSink::BinaryRightFirst { operation, right },
                    );
                }
                ExprOp::Unary(op) => {
                    let Some(value) = machine
                        .frames
                        .last_mut()
                        .and_then(|frame| frame.stack.pop())
                    else {
                        return Err(self.fault("E_EXPR_STACK", "missing unary operand", span));
                    };
                    let value = match op {
                        UnaryOp::Pos => Value::Int(value.as_int()),
                        UnaryOp::Neg => Value::Int(value.as_int().wrapping_neg()),
                        UnaryOp::Not => Value::Int(i64::from(!value.truthy())),
                        UnaryOp::BitNot => Value::Int(!value.as_int()),
                    };
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
                ExprOp::Binary(op) => {
                    let frame = machine.frames.last_mut().expect("checked expression frame");
                    let Some(right) = frame.stack.pop() else {
                        return Err(self.fault("E_EXPR_STACK", "missing right operand", span));
                    };
                    let Some(left) = frame.stack.pop() else {
                        return Err(self.fault("E_EXPR_STACK", "missing left operand", span));
                    };
                    let value = self.binary(op, left, right, span)?;
                    machine
                        .push_value(value)
                        .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
                }
            }
        }
    }

    fn advance_statement_graphics(
        &mut self,
        machine: &mut ExpressionMachine,
        mut state: GraphicsStatementState,
        span: Span,
    ) -> Result<Option<VmEvent>, VmEvent> {
        if matches!(
            state.command,
            GraphicsCommand::SpriteSetPosition
                | GraphicsCommand::SpriteMove
                | GraphicsCommand::SpriteGetColor
                | GraphicsCommand::GetColor
        ) && state.argument_count == 3
            && state.values.len() == 2
            && i32::try_from(state.values[1].as_int()).is_err()
        {
            return Err(self.fault("E_HOST_REQUEST", "graphics argument 2 out of range", span));
        }
        if !state.guarded
            && let Some((request, continuation, expect_created, failure)) =
                graphics_guard::statement_graphics_argument_guard(
                    state.command,
                    state.argument_count,
                    &state.values,
                )
        {
            state.guarded = true;
            machine.push(
                Vec::new().into(),
                ExpressionSink::StatementGraphicsGuard {
                    state,
                    expect_created,
                    failure,
                },
            );
            self.pending_sprite_generation = None;
            let event = self
                .suspend_host_with(request, continuation, span)
                .map_err(|fault| VmEvent::Fault { fault })?;
            return Ok(Some(event));
        }
        if let Some(expression) = state.arguments.get(state.next).cloned() {
            state.next += 1;
            machine.push(
                expression,
                ExpressionSink::StatementGraphicsArgument { state },
            );
            return Ok(None);
        }

        let mut values = state.values;
        if let Some((matrix, index_count)) = state.matrix {
            if index_count > values.len() {
                return Err(self.fault(
                    "E_EXPR_STATE",
                    "graphics statement matrix continuation has invalid indices",
                    span,
                ));
            }
            let index_values = values.split_off(values.len() - index_count);
            let indices = self.resolve_value_indices(matrix, &index_values, span)?;
            let (error, name) = match state.command {
                GraphicsCommand::DrawSprite => ("E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE"),
                _ => ("E_GDRAWG_COLOR_MATRIX", "GDRAWG"),
            };
            values.extend(self.color_matrix_values(matrix, indices, error, name, span)?);
        }
        let arguments = self.graphics_host_arguments(state.command, values);
        machine.push(Vec::new().into(), ExpressionSink::StatementGraphicsResult);
        let event = self
            .suspend_host_with(
                HostRequest::Graphics {
                    command: state.command,
                    arguments,
                    sprite_identity: state.sprite_identity,
                    selected_sprite_identity: state.selected_sprite_identity,
                    retained_sprites: None,
                },
                HostContinuation::ExpressionStatementGraphics,
                span,
            )
            .map_err(|fault| VmEvent::Fault { fault })?;
        Ok(Some(event))
    }

    fn continue_enum_files(
        &mut self,
        machine: &mut ExpressionMachine,
        directory: String,
        pattern: String,
        recursive: bool,
        output: Option<VariableId>,
        span: Span,
    ) -> Result<Option<VmEvent>, VmEvent> {
        let Some(path) = enum_files_path(&directory) else {
            machine
                .push_value(Value::Int(-1))
                .map_err(|message| self.fault("E_EXPR_STATE", message, span))?;
            return Ok(None);
        };
        let event = self
            .suspend_host_with(
                HostRequest::ListFiles { path, recursive },
                HostContinuation::ExpressionEnumFiles { pattern, output },
                span,
            )
            .map_err(|fault| VmEvent::Fault { fault })?;
        Ok(Some(event))
    }
}
