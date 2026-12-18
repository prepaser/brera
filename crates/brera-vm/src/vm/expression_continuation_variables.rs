use super::*;

pub(super) fn finish_varset_target(
    vm: &mut Vm,
    values: Vec<Value>,
    variable: VariableId,
    value: Option<ExprCode>,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    span: Span,
) -> Option<VmEvent> {
    let variable = match vm.resolve_reference_checked(variable, span) {
        Ok(variable) => variable,
        Err(event) => return Some(event),
    };
    let indices = match vm.resolve_target_indices(variable, &values, span) {
        Ok(indices) => indices,
        Err(event) => return Some(event),
    };
    let has_value = value.is_some();
    let has_start = start.is_some();
    let has_end = end.is_some();
    vm.start_values_expression(
        end.into_iter().chain(start).chain(value).collect(),
        ExpressionContinuation::VarSetApply {
            variable,
            indices,
            has_value,
            has_start,
            has_end,
        },
        span,
    )
}

pub(super) struct VarSetApplyContext {
    pub(super) variable: VariableId,
    pub(super) indices: Vec<i64>,
    pub(super) has_value: bool,
    pub(super) has_start: bool,
    pub(super) has_end: bool,
}

pub(super) fn finish_varset_apply(
    vm: &mut Vm,
    values: Vec<Value>,
    context: VarSetApplyContext,
    span: Span,
) -> Option<VmEvent> {
    let VarSetApplyContext {
        variable,
        indices,
        has_value,
        has_start,
        has_end,
    } = context;
    let expected = usize::from(has_value) + usize::from(has_start) + usize::from(has_end);
    if values.len() != expected {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "VARSET continuation has an invalid value count",
            span,
        ));
    }
    let mut next = 0;
    let end = has_end.then(|| {
        let result = i64::from(values[next].as_int() as i32);
        next += 1;
        result
    });
    let start = has_start.then(|| {
        let result = i64::from(values[next].as_int() as i32);
        next += 1;
        result
    });
    let value = if has_value {
        values[next].clone()
    } else {
        vm.program
            .variable_layouts
            .get(variable as usize)
            .map_or(Value::Int(0), default_value)
    };
    vm.varset(variable, indices, value, start, end, span).err()
}

pub(super) fn finish_character_varset(
    vm: &mut Vm,
    values: Vec<Value>,
    variable: VariableId,
    has_start: bool,
    has_end: bool,
    has_value: bool,
    span: Span,
) -> Option<VmEvent> {
    vm.apply_character_varset(variable, values, has_start, has_end, has_value, span)
        .err()
}
