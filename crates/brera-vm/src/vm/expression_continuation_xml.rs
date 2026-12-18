use super::*;

pub(super) fn finish_html_tag_split(
    vm: &mut Vm,
    values: Vec<Value>,
    output: VariableId,
    count: VariableId,
    count_index_count: usize,
    span: Span,
) -> Option<VmEvent> {
    if values.len() != 1 + count_index_count {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "HTML_TAGSPLIT continuation has an invalid value count",
            span,
        ));
    }
    let count = match vm.resolve_reference_checked(count, span) {
        Ok(variable) => variable,
        Err(event) => return Some(event),
    };
    let count_indices = match vm.resolve_target_indices(count, &values[1..], span) {
        Ok(indices) => indices,
        Err(event) => return Some(event),
    };
    let Some(parts) = crate::html::tag_split_era(&values[0].as_era_string()) else {
        return vm
            .set_checked(count, count_indices, Value::Int(-1), span)
            .err();
    };
    let output = match vm.resolve_reference_checked(output, span) {
        Ok(variable) => variable,
        Err(event) => return Some(event),
    };
    if let Err(event) = vm.set_checked(count, count_indices, Value::Int(parts.len() as i64), span) {
        return Some(event);
    }
    if let Err(fault) = vm.write_era_string_results(&parts, Some(output), span) {
        return Some(VmEvent::Fault { fault });
    }
    None
}
