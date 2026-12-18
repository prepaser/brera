use super::*;

pub(super) fn finish_array_copy(vm: &mut Vm, values: Vec<Value>, span: Span) -> Option<VmEvent> {
    let [source_name, destination_name] = values.as_slice() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "ARRAYCOPY continuation requires two values",
            span,
        ));
    };
    let Some(source_name) = dynamic_name_string(source_name) else {
        return Some(vm.fault(
            "E_ARRAYCOPY_SOURCE",
            "ARRAYCOPY source variable does not exist",
            span,
        ));
    };
    let Some(source) = vm.resolve_variable(&source_name) else {
        return Some(vm.fault(
            "E_ARRAYCOPY_SOURCE",
            "ARRAYCOPY source variable does not exist",
            span,
        ));
    };
    let Some(destination_name) = dynamic_name_string(destination_name) else {
        return Some(vm.fault(
            "E_ARRAYCOPY_DESTINATION",
            "ARRAYCOPY destination variable does not exist",
            span,
        ));
    };
    let Some(destination) = vm.resolve_variable(&destination_name) else {
        return Some(vm.fault(
            "E_ARRAYCOPY_DESTINATION",
            "ARRAYCOPY destination variable does not exist",
            span,
        ));
    };
    let source = match vm.resolve_reference_checked(source, span) {
        Ok(variable) => variable,
        Err(event) => return Some(event),
    };
    let destination = match vm.resolve_reference_checked(destination, span) {
        Ok(variable) => variable,
        Err(event) => return Some(event),
    };
    let source_layout_id = vm.reference_storage_layout(source);
    let destination_layout_id = vm.reference_storage_layout(destination);
    let source_layout = &vm.program.variable_layouts[source_layout_id as usize];
    let destination_layout = &vm.program.variable_layouts[destination_layout_id as usize];
    if source_layout.character
        || destination_layout.character
        || source_layout.value_type != destination_layout.value_type
        || source_layout.dimensions.len() != destination_layout.dimensions.len()
        || !(1..=3).contains(&source_layout.dimensions.len())
    {
        return Some(vm.fault(
            "E_ARRAYCOPY_TYPE",
            "ARRAYCOPY variables must be non-character arrays of equal type and rank",
            span,
        ));
    }
    if destination_layout.constant {
        return Some(vm.fault("E_CONST_WRITE", "cannot mutate a CONST array", span));
    }
    let source_dimensions = source_layout.dimensions.clone();
    let destination_dimensions = destination_layout.dimensions.clone();
    let storage_bound =
        vm.is_reference_storage_bound(source) || vm.is_reference_storage_bound(destination);
    let copied = if storage_bound {
        let Some(source_values) = vm.read_dense_values(source) else {
            return Some(vm.fault(
                "E_ARRAYCOPY_TYPE",
                "ARRAYCOPY source storage is unavailable",
                span,
            ));
        };
        let Some(mut destination_values) = vm.read_dense_values(destination) else {
            return Some(vm.fault(
                "E_ARRAYCOPY_TYPE",
                "ARRAYCOPY destination storage is unavailable",
                span,
            ));
        };
        let copied = copy_array_intersection(
            &source_values,
            &source_dimensions,
            &mut destination_values,
            &destination_dimensions,
        );
        copied && vm.write_dense_values(destination, &destination_values)
    } else if let (Some(values), Some(target)) = (
        vm.data.dense_variables[source as usize].clone(),
        vm.data.dense_variables[destination as usize].as_mut(),
    ) {
        copy_array_intersection(&values, &source_dimensions, target, &destination_dimensions)
    } else {
        vm.copy_stored_array_intersection(
            source,
            &source_dimensions,
            destination,
            &destination_dimensions,
        )
    };
    if copied && !storage_bound {
        vm.mark_dense_dirty(destination);
    }
    if copied {
        None
    } else {
        Some(vm.fault(
            "E_ARRAYCOPY_TYPE",
            "ARRAYCOPY variables must be non-empty arrays of equal rank",
            span,
        ))
    }
}
