use super::*;

pub(super) fn finish_throw(vm: &mut Vm, values: Vec<Value>, span: Span) -> Option<VmEvent> {
    let Some(value) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "THROW continuation requires one value",
            span,
        ));
    };
    Some(vm.fault("E_THROW", &value.as_string(), span))
}

pub(super) fn finish_assert(vm: &mut Vm, values: Vec<Value>, span: Span) -> Option<VmEvent> {
    let Some(value) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "ASSERT continuation requires one value",
            span,
        ));
    };
    if value.truthy() {
        None
    } else {
        Some(vm.fault("E_ASSERT", "ASSERT condition is false", span))
    }
}

pub(super) fn finish_skip_display(vm: &mut Vm, values: Vec<Value>, span: Span) -> Option<VmEvent> {
    let Some(value) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "SKIPDISP continuation requires one value",
            span,
        ));
    };
    vm.skip_display = value.truthy();
    vm.result = i64::from(vm.skip_display);
    if let Some(variable) = vm.variable_ids.get("RESULT").copied() {
        vm.set_internal(variable, vec![0], Value::Int(vm.result));
    }
    None
}

pub(super) fn finish_message_skip(vm: &mut Vm, values: Vec<Value>, span: Span) -> Option<VmEvent> {
    let Some(value) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "SKIPLOG continuation requires one value",
            span,
        ));
    };
    vm.set_message_skip(value.truthy());
    None
}
