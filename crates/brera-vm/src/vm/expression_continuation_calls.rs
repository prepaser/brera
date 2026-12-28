use super::*;

pub(super) fn finish_call(
    vm: &mut Vm,
    values: Vec<Value>,
    function: u32,
    jobs: ExpressionArgumentJobs,
    mut prepared: PreparedCallArguments,
    tail: bool,
    span: Span,
) -> Option<VmEvent> {
    if values.len() != jobs.len() {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "CALL continuation has an invalid value count",
            span,
        ));
    }
    for (job, value) in jobs.iter().zip(values) {
        prepared[job.index] = Some(PreparedCallArgument::Value(value));
    }
    match vm.enter_prepared_call(function, prepared, tail, span, false) {
        Ok(event) => event,
        Err(event) => Some(event),
    }
}

pub(super) struct DynamicCallContext {
    pub(super) arguments: Arc<[Option<ExprCode>]>,
    pub(super) tail: bool,
    pub(super) optional: bool,
    pub(super) expression_only: bool,
    pub(super) missing_target: Option<u32>,
}

pub(super) fn finish_dynamic_call(
    vm: &mut Vm,
    values: Vec<Value>,
    context: DynamicCallContext,
    span: Span,
) -> Option<VmEvent> {
    let Some(name) = values.first() else {
        return Some(vm.fault(
            "E_EXPR_STATE",
            "dynamic CALL continuation requires a function name",
            span,
        ));
    };
    let Some(raw_name) = dynamic::dynamic_call_name(name) else {
        if let Some(target) = context.missing_target {
            vm.pc = target;
            return None;
        }
        if context.optional {
            return None;
        }
        return Some(vm.fault(
            "E_CALL_TARGET",
            "unknown function <invalid UTF-16 name>",
            span,
        ));
    };
    let Some(function) = vm.dynamic_function_id(&raw_name) else {
        let name = vm.program.project_config.function_name_key(&raw_name);
        if vm.skipped_function(&raw_name) {
            return Some(vm.fault(
                "E_CALL_SKIPPED",
                &format!("function {name} was excluded after a compile error"),
                span,
            ));
        }
        if let Some(target) = context.missing_target {
            vm.pc = target;
            return None;
        }
        if context.optional {
            return None;
        }
        return Some(vm.fault("E_CALL_TARGET", &format!("unknown function {name}"), span));
    };
    let Some(target) = vm.program.function(function) else {
        return Some(vm.fault("E_CALL", "invalid function id", span));
    };
    if target.event
        && (context.expression_only || !vm.program.project_config.runtime_flag("CompatiCallEvent"))
    {
        return Some(vm.fault("E_CALL_EVENT", "CALL cannot target an event function", span));
    }
    if context.expression_only != target.return_type.is_some() {
        return Some(vm.fault(
            "E_CALL_TARGET_KIND",
            "dynamic call target has the wrong function kind",
            span,
        ));
    }
    vm.start_call(function, context.arguments, context.tail, span)
}
