use brera_core::{ExprCode, ExprCompiler, ExprOp, Interner, Span, UnaryOp, VariableId};
use smallvec::SmallVec;

use crate::store::flatten_index;

use super::{
    ExpressionMachine, InputState, OutputTransaction, PendingExpression, RuntimeFault, Value, Vm,
    VmEvent,
};

const BUDGET: u32 = 100_000;
const MAX_YIELDS: usize = 100;

impl Vm {
    pub fn evaluate_expression(&self, source: &str) -> Result<Value, RuntimeFault> {
        let span = Span::line(0, 1, source.len());
        let source = source.trim();
        if source.is_empty() {
            return Err(self.runtime_fault("E_REPL_EMPTY", "expression is empty", span));
        }
        if let Some(variable) = self.resolve_variable(source)
            && let Some(layout) = self.resolved_layout(variable)
            && !layout.forbidden
            && !layout.character
            && !layout.reference
            && layout.computed == brera_core::ComputedVariable::None
            && !layout.dimensions.contains(&0)
            && (layout.dynamic || layout.dimensions.len() <= 1)
        {
            let value = self.get_resolved(variable, &[]);
            if !matches!(value, Value::Empty) {
                return Ok(value.clone());
            }
        }
        if let Some(value) = self.evaluate_pure_expression(source, span) {
            return Ok(value);
        }
        let mut snapshot = self.snapshot_compact();
        snapshot.host_wait = None;
        if matches!(snapshot.pending_event, Some(VmEvent::HostRequest { .. })) {
            snapshot.pending_event = None;
        }
        let mut vm = Self::restore_with_metadata(
            self.program.clone(),
            snapshot,
            Some(self.metadata.clone()),
        )
        .map_err(|error| {
            self.runtime_fault(
                "E_REPL_SNAPSHOT",
                &format!("could not isolate runtime state: {error}"),
                span,
            )
        })?;
        let expression = vm.compile_repl_expression(source, span)?;
        vm.prepare_repl();

        let initial = vm.continue_expression(PendingExpression::Return {
            machine: ExpressionMachine::new(expression),
            expressions: std::sync::Arc::from([]),
            next: 0,
            values: Vec::new(),
            function_value: true,
            return_depth: None,
            span,
        });
        if let Some(event) = initial {
            return match event {
                VmEvent::Halt { .. } => Ok(vm.function_result),
                VmEvent::Fault { fault } => Err(fault),
                _ => Err(self.repl_suspension_fault(span)),
            };
        }

        for _ in 0..MAX_YIELDS {
            match vm.run(BUDGET) {
                VmEvent::Halt { .. } => return Ok(vm.function_result),
                VmEvent::Fault { fault } => return Err(fault),
                VmEvent::OutputBatch { .. } | VmEvent::Yield => {}
                VmEvent::NeedInput { .. }
                | VmEvent::HostRequest { .. }
                | VmEvent::Quit { .. }
                | VmEvent::DebugPause { .. } => {
                    return Err(self.repl_suspension_fault(span));
                }
            }
        }
        Err(self.runtime_fault(
            "E_REPL_BUDGET",
            "expression exceeded the REPL execution budget",
            span,
        ))
    }

    pub(super) fn evaluate_pure_expression(&self, source: &str, span: Span) -> Option<Value> {
        let mut variables = self.metadata.dynamic_variables.clone();
        let mut strings = self.metadata.dynamic_strings.clone();
        let aliases = self.dynamic_aliases();
        let expression = ExprCompiler::compile_named_with_options(
            source,
            &mut variables,
            &mut strings,
            Some(&aliases),
            Some(&self.function_ids),
            Some(&self.dynamic_index_names),
            None,
            self.expression_binding_options(),
            span,
        )
        .ok()?;
        if variables.len() != self.program.variables.len()
            || super::dynamic::references_internal_variables(
                &expression,
                &self.metadata.temporary_variables,
            )
            || brera_core::has_invalid_expression_type(&self.program, &expression, span, false)
        {
            return None;
        }
        self.evaluate_pure_value(&expression, &strings, span)
    }

    fn evaluate_pure_value(
        &self,
        code: &ExprCode,
        strings: &Interner,
        span: Span,
    ) -> Option<Value> {
        match code.as_slice() {
            [ExprOp::String(id)] => Some(Value::String(strings.get(*id)?.to_owned())),
            [ExprOp::Load(variable)] => self.evaluate_pure_load(*variable, &[], span),
            [ExprOp::LoadIndexed(indexed)] => self.evaluate_pure_indexed(indexed, strings, span),
            _ => self
                .evaluate_pure_integer_code(code, strings, span)
                .map(Value::Int),
        }
    }

    fn evaluate_pure_load(&self, source: VariableId, indices: &[i64], span: Span) -> Option<Value> {
        let variable = self.resolve_reference_checked(source, span).ok()?;
        let layout = self.resolved_layout(variable)?;
        if layout.forbidden || layout.computed != brera_core::ComputedVariable::None {
            return None;
        }
        if self.program.translations.has_name_tables()
            && self.translation_table_for_variable(source).is_some()
        {
            return None;
        }
        let indices = if layout.character {
            self.normalize_variable_indices(variable, indices, span)
                .ok()?
        } else {
            flatten_index(&layout.dimensions, indices)?;
            indices.to_vec()
        };
        Some(self.get_resolved(variable, &indices).clone())
    }

    fn evaluate_pure_indexed(
        &self,
        indexed: &brera_core::IndexedExpr,
        strings: &Interner,
        span: Span,
    ) -> Option<Value> {
        let variable = self
            .resolve_reference_checked(indexed.variable, span)
            .ok()?;
        let indices = indexed
            .indices
            .iter()
            .enumerate()
            .map(|(dimension, index)| {
                let value = self.evaluate_pure_value(index, strings, span)?;
                self.variable_index(variable, dimension, indexed.indices.len(), value, span)
                    .ok()
            })
            .collect::<Option<Vec<_>>>()?;
        self.evaluate_pure_load(indexed.variable, &indices, span)
    }

    fn evaluate_pure_integer_code(
        &self,
        code: &ExprCode,
        strings: &Interner,
        span: Span,
    ) -> Option<i64> {
        let mut stack = SmallVec::<[i64; 4]>::new();
        for op in code {
            let value = match op {
                ExprOp::Int(value) => *value,
                ExprOp::Load(variable) => match self.evaluate_pure_load(*variable, &[], span)? {
                    Value::Int(value) => value,
                    _ => return None,
                },
                ExprOp::LoadIndexed(indexed) => {
                    match self.evaluate_pure_indexed(indexed, strings, span)? {
                        Value::Int(value) => value,
                        _ => return None,
                    }
                }
                ExprOp::Unary(op) => {
                    let value = stack.pop()?;
                    match op {
                        UnaryOp::Pos => value,
                        UnaryOp::Neg => value.wrapping_neg(),
                        UnaryOp::Not => i64::from(value == 0),
                        UnaryOp::BitNot => !value,
                    }
                }
                ExprOp::Binary(op) => {
                    let right = stack.pop()?;
                    let left = stack.pop()?;
                    self.binary_integer(*op, left, right, span).ok()?
                }
                ExprOp::BinaryRightFirst(expression) => {
                    let right = stack.pop()?;
                    if right == 0 {
                        return None;
                    }
                    let left = self.evaluate_pure_integer_code(&expression.left, strings, span)?;
                    self.binary_integer(expression.operation, left, right, span)
                        .ok()?
                }
                _ => return None,
            };
            stack.push(value);
        }
        (stack.len() == 1).then(|| stack[0])
    }

    fn compile_repl_expression(
        &mut self,
        source: &str,
        span: Span,
    ) -> Result<ExprCode, RuntimeFault> {
        let aliases = self.dynamic_aliases();
        let options = self.expression_binding_options();
        let result = {
            let mut variables = self.dynamic_variables.transaction();
            let mut strings = self.dynamic_strings.transaction();
            match ExprCompiler::compile_named_with_options(
                source,
                &mut variables,
                &mut strings,
                Some(&aliases),
                Some(&self.function_ids),
                Some(&self.dynamic_index_names),
                None,
                options,
                span,
            ) {
                Err(diagnostic) => Err((
                    "E_REPL_SYNTAX",
                    format!("invalid REPL expression: {}", diagnostic.message),
                    diagnostic.span,
                )),
                Ok(_) if variables.len() != self.program.variables.len() => Err((
                    "E_REPL_VARIABLE",
                    "expression references an unknown variable".to_owned(),
                    span,
                )),
                Ok(expression)
                    if super::dynamic::references_internal_variables(
                        &expression,
                        &self.metadata.temporary_variables,
                    ) =>
                {
                    Err((
                        "E_REPL_VARIABLE",
                        "expression references an unknown variable".to_owned(),
                        span,
                    ))
                }
                Ok(expression)
                    if brera_core::has_invalid_expression_type(
                        &self.program,
                        &expression,
                        span,
                        true,
                    ) =>
                {
                    Err((
                        "E_REPL_SYNTAX",
                        super::dynamic::INVALID_DYNAMIC_EXPRESSION.to_owned(),
                        span,
                    ))
                }
                Ok(expression) => {
                    strings.commit();
                    Ok(expression)
                }
            }
        };
        result.map_err(|(code, message, span)| self.runtime_fault(code, &message, span))
    }

    fn prepare_repl(&mut self) {
        self.call_stack.clear();
        self.output = OutputTransaction::default();
        self.pending_event = None;
        self.pending_begin = None;
        self.pending_expressions.clear();
        self.input = InputState::default();
        self.host_wait = None;
        self.save_game = None;
        self.default_title = None;
        self.shop_task = None;
        self.ablup_task = None;
        self.train_task = None;
        self.halted = false;
        self.function_result = Value::Empty;
    }

    fn repl_suspension_fault(&self, span: Span) -> RuntimeFault {
        self.runtime_fault(
            "E_REPL_SUSPEND",
            "expression attempted input or host I/O",
            span,
        )
    }
}
