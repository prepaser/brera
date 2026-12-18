use super::*;

impl Vm {
    pub(super) fn finish_expression_mutation(
        &mut self,
        machine: &mut ExpressionMachine,
        variable: VariableId,
        indices: Vec<i64>,
        delta: i64,
        postfix: bool,
        span: Span,
    ) -> Result<(), VmEvent> {
        let current = self.get_checked(variable, &indices, span)?.as_int();
        let updated = current.wrapping_add(delta);
        self.set_checked(variable, indices, Value::Int(updated), span)?;
        machine
            .push_value(Value::Int(if postfix { current } else { updated }))
            .map_err(|message| self.fault("E_EXPR_STATE", message, span))
    }
}
