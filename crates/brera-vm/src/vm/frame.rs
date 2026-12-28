use brera_core::{ExprCode, Span, ValueType, VariableId};

use crate::store::unflatten_index;

use super::shop::ShopStage;
use super::{
    CallFrame, DISPATCH_STAGE, DenseVariableSpare, ExpressionContinuation, ExpressionProgress,
    FrameInitializationCall, FrameVariableState, LiveReferenceStorage, MAX_REFERENCE_STORAGES,
    PendingExpression, RuntimePhase, Value, Vm, VmEvent, default_value, next_dispatch,
};

const MAX_FRAME_REPLACEMENT_VALUES: usize = 1_000_000;

pub(super) struct FrameDenseSpares {
    common: smallvec::SmallVec<[(VariableId, Option<DenseVariableSpare>); 4]>,
    other: std::collections::HashMap<VariableId, DenseVariableSpare>,
}

impl FrameDenseSpares {
    pub(super) fn new(variables: &[VariableId]) -> Self {
        Self {
            common: variables.iter().copied().map(|id| (id, None)).collect(),
            other: std::collections::HashMap::new(),
        }
    }

    pub(super) fn remove(&mut self, variable: &VariableId) -> Option<DenseVariableSpare> {
        if let Some((_, spare)) = self.common.iter_mut().find(|(id, _)| id == variable) {
            spare.take()
        } else {
            self.other.remove(variable)
        }
    }

    fn insert(&mut self, variable: VariableId, spare: DenseVariableSpare) {
        if let Some((_, current)) = self.common.iter_mut().find(|(id, _)| *id == variable) {
            *current = Some(spare);
        } else {
            self.other.insert(variable, spare);
        }
    }

    #[cfg(test)]
    pub(super) fn get(&self, variable: &VariableId) -> Option<&DenseVariableSpare> {
        self.common
            .iter()
            .find(|(id, _)| id == variable)
            .and_then(|(_, spare)| spare.as_ref())
            .or_else(|| self.other.get(variable))
    }
}

impl Vm {
    pub(super) fn finish_return(
        &mut self,
        mut values: Vec<Value>,
        function_value: bool,
        return_depth: Option<usize>,
        span: Span,
    ) -> Option<VmEvent> {
        if function_value {
            let return_type = self
                .current_function
                .and_then(|function| self.program.function(function))
                .and_then(|function| function.return_type);
            self.function_result = values
                .first()
                .cloned()
                .unwrap_or_else(|| match return_type {
                    Some(ValueType::String) => Value::String(String::new()),
                    _ => Value::Int(0),
                });
        } else {
            if let Some(return_type) = self
                .call_stack
                .last()
                .and_then(|frame| frame.expression_return_type)
            {
                self.function_result = match return_type {
                    ValueType::String => Value::String(String::new()),
                    ValueType::Integer => Value::Int(0),
                };
            }
            if values.is_empty() {
                values.push(Value::Int(0));
            }
            self.set_return_results(values);
        }
        self.return_from_frame(self.result, return_depth, span)
    }

    pub(super) fn return_from_frame(
        &mut self,
        result: i64,
        return_depth: Option<usize>,
        span: Span,
    ) -> Option<VmEvent> {
        let reference_sources = self.frame_reference_sources(self.current_function);
        self.clear_frame_reference_bindings(self.current_function);
        if let Some(mut frame) = self.call_stack.pop() {
            if !frame.temporary_state.is_empty() {
                self.restore_temporary_state(std::mem::take(&mut frame.temporary_state));
            }
            self.capture_frame_reference_sources(&mut frame.frame_state, &reference_sources);
            self.clear_discarded_frame_variables(&frame.tail_reference_sources);
            let stop_chain = frame.event_dispatch && frame.event_single && result == 1;
            if frame.event_dispatch
                && self.system_phase == RuntimePhase::Loading
                && self
                    .current_function
                    .and_then(|function| self.program.function(function))
                    .is_some_and(|function| !function.event)
                && (frame.dispatch_remaining.is_empty()
                    || frame.dispatch_remaining.first() == Some(&DISPATCH_STAGE))
                && let Some(begin) = self.pending_begin.take()
            {
                frame.dispatch_remaining.clear();
                self.train_control.skip_print = false;
                return self.apply_begin(begin);
            }
            if let Some(next) = next_dispatch(&mut frame, stop_chain) {
                let Some(target) = self.program.function(next).cloned() else {
                    return Some(self.fault("E_EVENT_CHAIN", "invalid event handler id", span));
                };
                let temporary_state =
                    self.capture_reentered_temporaries(next, frame.function, false);
                if self.frame_has_suspending_initializer(next) {
                    let initialization = FrameInitializationCall::Dispatch {
                        function: next,
                        caller_function: frame.function,
                        frame_state: frame.frame_state.clone(),
                        temporary_state: temporary_state.clone(),
                        return_pc: frame.return_pc,
                        event_dispatch: frame.event_dispatch,
                        event_single: frame.event_dispatch && target.event_single,
                        dispatch_remaining: frame.dispatch_remaining.clone(),
                        dispatch_terminal: frame.dispatch_terminal,
                        expression_return_type: frame.expression_return_type,
                    };
                    match self.reset_frame_variables_for_call(next, initialization) {
                        Ok(Some(event)) => return Some(event),
                        Ok(None) => {}
                        Err(event) => {
                            self.restore_temporary_state(temporary_state);
                            return Some(event);
                        }
                    }
                } else if let Err(event) = self.reset_frame_variables(Some(next)) {
                    self.restore_temporary_state(temporary_state);
                    return Some(event);
                }
                frame.temporary_state = temporary_state;
                frame.event_single = frame.event_dispatch && target.event_single;
                self.call_stack.push(frame);
                self.set_current_function(Some(next));
                self.pc = target.entry;
                None
            } else if frame.dispatch_terminal {
                self.prune_reference_storages();
                if let Some(begin) = self.pending_begin.take() {
                    self.train_control.skip_print = false;
                    return self.apply_begin(begin);
                }
                self.halted = true;
                Some(VmEvent::Halt {
                    result: self.result,
                })
            } else {
                self.pc = frame.return_pc;
                self.set_current_function(frame.function);
                self.restore_frame_state(frame.frame_state);
                #[cfg(target_arch = "wasm32")]
                if self.jit.functions.returned(self.call_stack.len()) {
                    self.jit.retired += 1;
                }
                if self.current_function.is_none()
                    && self.call_stack.is_empty()
                    && self
                        .shop_task
                        .as_ref()
                        .is_none_or(|task| task.stage != ShopStage::WaitEventShop)
                    && let Some(begin) = self.pending_begin.take()
                {
                    self.train_control.skip_print = false;
                    return self.apply_begin(begin);
                }
                if return_depth == Some(self.call_stack.len()) {
                    Some(VmEvent::Yield)
                } else {
                    None
                }
            }
        } else {
            if let Some(begin) = self.pending_begin.take() {
                self.train_control.skip_print = false;
                return self.apply_begin(begin);
            }
            self.halted = true;
            Some(VmEvent::Halt {
                result: self.result,
            })
        }
    }

    pub(super) fn frame_variable_ids(&self, function: Option<u32>) -> &[VariableId] {
        function
            .and_then(|id| self.function_frame_variables.get(id as usize))
            .map(Vec::as_slice)
            .unwrap_or(&self.frame_global_variables)
    }

    pub(super) fn capture_reentered_temporaries(
        &mut self,
        function: u32,
        active: Option<u32>,
        tail: bool,
    ) -> Vec<FrameVariableState> {
        let Some(function_data) = self.program.function(function) else {
            return Vec::new();
        };
        if function_data.temporary_variables.is_empty() {
            return Vec::new();
        }
        if active != Some(function)
            && !self
                .call_stack
                .iter()
                .any(|frame| frame.function == Some(function))
        {
            return Vec::new();
        }
        let variables = function_data
            .temporary_variables
            .iter()
            .copied()
            .filter(|variable| {
                !tail
                    || self.call_stack.last().is_none_or(|frame| {
                        !frame
                            .temporary_state
                            .iter()
                            .any(|state| state.variable == *variable)
                    })
            })
            .collect::<Vec<_>>();
        variables
            .into_iter()
            .map(|variable| {
                let default = if self.metadata.for_step_variables.contains(&variable) {
                    Value::Empty
                } else {
                    self.program
                        .variable_layouts
                        .get(variable as usize)
                        .map(default_value)
                        .unwrap_or_default()
                };
                FrameVariableState {
                    variable,
                    scalar: self
                        .data
                        .variables
                        .get_mut(variable as usize)
                        .map(|value| std::mem::replace(value, default))
                        .unwrap_or_default(),
                    dense: None,
                    dense_dirty: None,
                    dense_dirty_indices: None,
                    sparse: Vec::new(),
                    sparse_defaults: Vec::new(),
                    reference: None,
                    reference_storage: None,
                    storage: None,
                }
            })
            .collect()
    }

    pub(super) fn restore_temporary_state(&mut self, states: Vec<FrameVariableState>) {
        for state in states {
            if let Some(slot) = self.data.variables.get_mut(state.variable as usize) {
                *slot = state.scalar;
            }
        }
    }

    fn frame_initializer_ids(&self, function: Option<u32>) -> &[VariableId] {
        function
            .and_then(|id| self.function_frame_initializers.get(id as usize))
            .map(Vec::as_slice)
            .unwrap_or(&self.frame_global_initializers)
    }

    fn frame_dense_length(&self, variable: VariableId) -> Option<usize> {
        self.data
            .frame_dense_lengths
            .get(variable as usize)
            .copied()
            .flatten()
    }

    pub(super) fn clear_frame_reference_bindings(&mut self, function: Option<u32>) {
        if self.data.reference_bindings.is_empty()
            && self.data.reference_storage_bindings.is_empty()
        {
            return;
        }
        let program = self.program.clone();
        let Some(function) = function.and_then(|id| program.function(id)) else {
            return;
        };
        for &variable in &function.local_variables {
            if self
                .program
                .variable_layouts
                .get(variable as usize)
                .is_some_and(|layout| layout.reference)
            {
                self.invalidate_array_find_cache(variable);
                self.data.reference_bindings.remove(&variable);
                self.data.reference_storage_bindings.remove(&variable);
            }
        }
    }

    pub(super) fn prune_reference_storages(&mut self) {
        if self.data.reference_storages.is_empty() {
            return;
        }
        let mut live = self
            .data
            .reference_storage_bindings
            .values()
            .copied()
            .collect::<std::collections::HashSet<_>>();
        for frame in &self.call_stack {
            for state in &frame.frame_state {
                if let Some(storage) = state.storage.or(state.reference_storage) {
                    live.insert(storage);
                }
            }
        }
        for pending in &self.pending_expressions {
            let PendingExpression::Values { continuation, .. } = pending else {
                continue;
            };
            let ExpressionContinuation::FrameInitializer { call, .. } = continuation.as_ref()
            else {
                continue;
            };
            let states = match call {
                FrameInitializationCall::Statement { frame_state, .. }
                | FrameInitializationCall::Expression { frame_state, .. }
                | FrameInitializationCall::Dispatch { frame_state, .. } => frame_state,
                FrameInitializationCall::Startup { .. } => continue,
            };
            for state in states {
                if let Some(storage) = state.storage.or(state.reference_storage) {
                    live.insert(storage);
                }
            }
        }
        self.data
            .reference_storages
            .retain(|storage, _| live.contains(storage));
    }

    pub(super) fn frame_reference_sources(&self, function: Option<u32>) -> Vec<VariableId> {
        if self.data.reference_bindings.is_empty()
            && self.data.reference_storage_bindings.is_empty()
        {
            return Vec::new();
        }
        let Some(function) = function.and_then(|id| self.program.function(id)) else {
            return Vec::new();
        };
        function
            .local_variables
            .iter()
            .filter_map(|variable| {
                (!self.data.reference_storage_bindings.contains_key(variable))
                    .then(|| self.data.reference_bindings.get(variable).copied())
                    .flatten()
            })
            .collect()
    }

    pub(super) fn expose_frame_reference_sources(
        &mut self,
        states: &mut [FrameVariableState],
        sources: &[VariableId],
    ) {
        for (index, &source) in sources.iter().enumerate() {
            if sources[..index].contains(&source) {
                continue;
            }
            let Some(position) = states.iter().position(|state| state.variable == source) else {
                continue;
            };
            if states[position].storage.is_some() || states[position].reference_storage.is_some() {
                continue;
            }
            let replacement = self.variable_frame_state(source);
            let saved = std::mem::replace(&mut states[position], replacement);
            self.restore_frame_state_unpruned(vec![saved]);
        }
    }

    pub(super) fn capture_frame_reference_sources(
        &mut self,
        states: &mut [FrameVariableState],
        sources: &[VariableId],
    ) {
        for (index, &source) in sources.iter().enumerate() {
            if sources[..index].contains(&source) {
                continue;
            }
            let Some(position) = states.iter().position(|state| state.variable == source) else {
                continue;
            };
            if states[position].storage.is_some() || states[position].reference_storage.is_some() {
                continue;
            }
            states[position] = self.take_variable_frame_state(source);
        }
    }

    fn clear_discarded_frame_variables(&mut self, variables: &[VariableId]) {
        for &variable in variables {
            drop(self.take_variable_frame_state(variable));
        }
    }

    pub(super) fn save_frame_state(
        &mut self,
        function: Option<u32>,
    ) -> Result<Vec<FrameVariableState>, VmEvent> {
        self.validate_frame_replacements(function)?;
        let variable_count = self.frame_variable_ids(function).len();
        let mut states = self.frame_state_spares.pop().unwrap_or_default();
        states.clear();
        states.reserve(variable_count);
        for index in 0..variable_count {
            let variable = self.frame_variable_ids(function)[index];
            states.push(self.take_variable_frame_state(variable));
        }
        Ok(states)
    }

    pub(super) fn move_reference_storage(
        &mut self,
        state: &mut FrameVariableState,
    ) -> Result<u64, VmEvent> {
        if let Some(storage) = state.storage {
            return Ok(storage);
        }
        if self.data.reference_storages.len() >= MAX_REFERENCE_STORAGES {
            return Err(self.fault(
                "E_REFERENCE_STORAGE_LIMIT",
                "too many live reference array storages",
                Span::default(),
            ));
        }
        let mut storage = self.variable_frame_state(state.variable);
        std::mem::swap(&mut storage, state);
        storage.storage = None;
        storage.reference_storage = None;
        let mut id = self.data.next_reference_storage.max(1);
        loop {
            if self.data.reference_storages.contains_key(&id) {
                id = id.wrapping_add(1).max(1);
                continue;
            }
            self.data.next_reference_storage = id.wrapping_add(1).max(1);
            self.data
                .reference_storages
                .insert(id, LiveReferenceStorage::new(storage));
            state.storage = Some(id);
            return Ok(id);
        }
    }

    pub(super) fn bind_reference_storage(&mut self, variable: VariableId, storage: u64) {
        self.invalidate_array_find_cache(variable);
        if let Some(source) = self
            .data
            .reference_storages
            .get(&storage)
            .map(|stored| stored.frame.variable)
        {
            self.invalidate_array_find_cache(source);
        }
        self.data
            .reference_storage_bindings
            .insert(variable, storage);
    }

    pub(super) fn reference_storage_binding(&self, variable: VariableId) -> Option<u64> {
        self.data.reference_storage_bindings.get(&variable).copied()
    }

    pub(super) fn validate_frame_replacements(&self, function: Option<u32>) -> Result<(), VmEvent> {
        for &variable in self.frame_variable_ids(function) {
            let Some(length) = self.frame_dense_length(variable) else {
                continue;
            };
            if length > MAX_FRAME_REPLACEMENT_VALUES {
                return Err(self.fault(
                    "E_VARIABLE_SIZE",
                    "frame variable size exceeds the runtime limit",
                    Span::default(),
                ));
            }
        }
        Ok(())
    }

    fn take_variable_frame_state(&mut self, variable: VariableId) -> FrameVariableState {
        let replacement = if self
            .data
            .dense_variables
            .get(variable as usize)
            .is_some_and(Option::is_some)
        {
            self.program
                .variable_layouts
                .get(variable as usize)
                .map(default_value)
                .map(|default| {
                    let length = self.frame_dense_length(variable).unwrap_or_default();
                    let (mut values, mut dirty, mut dirty_indices) = self
                        .frame_dense_spares
                        .remove(&variable)
                        .unwrap_or_default();
                    values.resize(length, default.clone());
                    dirty.resize(length, false);
                    for index in dirty_indices.drain(..) {
                        if let (Some(value), Some(flag)) =
                            (values.get_mut(index), dirty.get_mut(index))
                        {
                            value.clone_from(&default);
                            *flag = false;
                        }
                    }
                    (values, dirty, dirty_indices)
                })
        } else {
            None
        };
        let (replacement_values, replacement_dirty, replacement_dirty_indices) =
            replacement.unwrap_or_default();
        let dense = self
            .data
            .dense_variables
            .get_mut(variable as usize)
            .and_then(Option::as_mut)
            .map(|values| std::mem::replace(values, replacement_values));
        if self
            .data
            .dense_dirty_indices
            .get(variable as usize)
            .is_some_and(Option::is_none)
        {
            let indices = self
                .data
                .dense_dirty
                .get(variable as usize)
                .and_then(Option::as_ref)
                .map(|dirty| {
                    dirty
                        .iter()
                        .enumerate()
                        .filter_map(|(index, flag)| flag.then_some(index))
                        .collect()
                });
            if let Some(slot) = self.data.dense_dirty_indices.get_mut(variable as usize) {
                *slot = indices;
            }
        }
        let dense_dirty = self
            .data
            .dense_dirty
            .get_mut(variable as usize)
            .and_then(Option::as_mut)
            .map(|dirty| std::mem::replace(dirty, replacement_dirty));
        let dense_dirty_indices = self
            .data
            .dense_dirty_indices
            .get_mut(variable as usize)
            .and_then(Option::as_mut)
            .map(|indices| std::mem::replace(indices, replacement_dirty_indices));
        let (sparse, sparse_defaults) = if self
            .program
            .variable_layouts
            .get(variable as usize)
            .is_some_and(|layout| !layout.dimensions.is_empty())
        {
            self.invalidate_array_find_cache(variable);
            let sparse = if dense.is_some() {
                Vec::new()
            } else {
                self.take_sparse_variable(variable)
            };
            let defaults = if self.data.sparse_defaults.is_empty() {
                Vec::new()
            } else {
                self.data.sparse_defaults.take_variable(variable)
            };
            (sparse, defaults)
        } else {
            (Vec::new(), Vec::new())
        };
        FrameVariableState {
            variable,
            scalar: self
                .data
                .variables
                .get(variable as usize)
                .cloned()
                .unwrap_or_default(),
            dense,
            dense_dirty,
            dense_dirty_indices,
            sparse,
            sparse_defaults,
            reference: self.data.reference_bindings.get(&variable).copied(),
            reference_storage: self.data.reference_storage_bindings.get(&variable).copied(),
            storage: None,
        }
    }

    fn variable_frame_state(&self, variable: VariableId) -> FrameVariableState {
        FrameVariableState {
            variable,
            scalar: self
                .data
                .variables
                .get(variable as usize)
                .cloned()
                .unwrap_or_default(),
            dense: self
                .data
                .dense_variables
                .get(variable as usize)
                .cloned()
                .flatten(),
            dense_dirty: self
                .data
                .dense_dirty
                .get(variable as usize)
                .cloned()
                .flatten(),
            dense_dirty_indices: self
                .data
                .dense_dirty_indices
                .get(variable as usize)
                .cloned()
                .flatten()
                .or_else(|| {
                    self.data
                        .dense_dirty
                        .get(variable as usize)
                        .and_then(Option::as_ref)
                        .map(|dirty| {
                            dirty
                                .iter()
                                .enumerate()
                                .filter_map(|(index, flag)| flag.then_some(index))
                                .collect()
                        })
                }),
            sparse: if self.data.sparse_variable_ids.contains(&variable) {
                self.data
                    .indexed_variables
                    .variable(variable)
                    .into_iter()
                    .flatten()
                    .map(|(indices, value)| (indices.clone(), value.clone()))
                    .collect()
            } else {
                Vec::new()
            },
            sparse_defaults: self
                .data
                .sparse_defaults
                .iter()
                .filter(|(id, _, _, _)| *id == variable)
                .map(|(_, indices, dimensions, value)| {
                    (
                        indices.into_iter().collect(),
                        dimensions.to_vec(),
                        value.clone(),
                    )
                })
                .collect(),
            reference: self.data.reference_bindings.get(&variable).copied(),
            reference_storage: self.data.reference_storage_bindings.get(&variable).copied(),
            storage: None,
        }
    }

    fn take_sparse_variable(&mut self, variable: VariableId) -> Vec<(Vec<i64>, Value)> {
        if self.data.sparse_variable_ids.is_empty()
            || !self.data.sparse_variable_ids.remove(&variable)
        {
            return Vec::new();
        }
        self.data
            .indexed_variables
            .remove_variable(variable)
            .into_iter()
            .collect()
    }

    pub(super) fn capture_dynamic_declaration_scope(&mut self, variable: VariableId) {
        let Some(position) = self.call_stack.last().and_then(|frame| {
            frame
                .frame_state
                .iter()
                .position(|state| state.variable == variable)
        }) else {
            return;
        };
        let state = self.variable_frame_state(variable);
        self.call_stack
            .last_mut()
            .expect("frame position came from the current call stack")
            .frame_state[position] = state;
    }

    pub(super) fn reset_frame_variables(&mut self, function: Option<u32>) -> Result<(), VmEvent> {
        self.reset_frame_storage(function)?;
        let initializer_count = self.frame_initializer_ids(function).len();
        for index in 0..initializer_count {
            let variable = self.frame_initializer_ids(function)[index];
            self.initialize_variable(variable)?;
        }
        Ok(())
    }

    fn reset_frame_storage(&mut self, function: Option<u32>) -> Result<(), VmEvent> {
        self.validate_frame_replacements(function)?;
        let variable_count = self.frame_variable_ids(function).len();
        for index in 0..variable_count {
            let variable = self.frame_variable_ids(function)[index];
            if !self.array_find_cache.is_empty() {
                self.invalidate_array_find_cache(variable);
            }
            if !self.data.reference_bindings.is_empty() {
                self.data.reference_bindings.remove(&variable);
            }
            if !self.data.reference_storage_bindings.is_empty() {
                self.data.reference_storage_bindings.remove(&variable);
            }
            if !self.data.sparse_defaults.is_empty() {
                self.data.sparse_defaults.remove_variable(variable);
            }
            let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
                continue;
            };
            if layout.reference {
                continue;
            }
            if layout.dimensions.is_empty() {
                if let Some(value) = self.data.variables.get_mut(variable as usize) {
                    *value = default_value(layout);
                }
                continue;
            }
            let default = default_value(layout);
            if self
                .data
                .dense_variables
                .get(variable as usize)
                .is_none_or(Option::is_none)
            {
                self.take_sparse_variable(variable);
            }
            if let Some(length) = self.frame_dense_length(variable)
                && self.reset_dense_array(variable, length, &default)
            {
                continue;
            }
            self.data.variables[variable as usize] = default;
        }
        Ok(())
    }

    pub(super) fn reset_frame_variables_for_call(
        &mut self,
        function: u32,
        call: FrameInitializationCall,
    ) -> Result<Option<VmEvent>, VmEvent> {
        self.reset_frame_storage(Some(function))?;
        let variables = self.frame_initializer_ids(Some(function)).to_vec();
        let first_suspending = variables.iter().position(|variable| {
            self.program
                .variable_layouts
                .get(*variable as usize)
                .is_some_and(|layout| {
                    layout
                        .initial_values
                        .iter()
                        .any(|code| self.initializer_suspends(code))
                })
        });
        for (index, variable) in variables.iter().copied().enumerate() {
            if Some(index) == first_suspending {
                let Some(layout) = self
                    .program
                    .variable_layouts
                    .get(variable as usize)
                    .cloned()
                else {
                    continue;
                };
                let continuation = ExpressionContinuation::FrameInitializer {
                    call,
                    variables,
                    variable_index: index,
                    value_index: 0,
                };
                let pending_depth = self.pending_expressions.len();
                let event = self.start_values_expression(
                    vec![layout.initial_values[0].clone()],
                    continuation,
                    layout.initializer_span,
                );
                if self.pending_expressions.len() > pending_depth
                    && let Some(PendingExpression::Values { continuation, .. }) =
                        self.pending_expressions.last_mut()
                    && let ExpressionContinuation::FrameInitializer {
                        call:
                            FrameInitializationCall::Expression {
                                resume_after_host, ..
                            },
                        ..
                    } = continuation.as_mut()
                {
                    *resume_after_host = true;
                }
                return Ok(Some(event.unwrap_or(VmEvent::Yield)));
            }
            self.initialize_variable(variable)?;
        }
        Ok(None)
    }

    pub(super) fn frame_has_suspending_initializer(&self, function: u32) -> bool {
        self.frame_initializer_ids(Some(function))
            .iter()
            .any(|variable| {
                self.program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_some_and(|layout| {
                        layout
                            .initial_values
                            .iter()
                            .any(|code| self.initializer_suspends(code))
                    })
            })
    }

    fn initializer_suspends(&self, code: &ExprCode) -> bool {
        let mut suspends = false;
        brera_core::visit_builtin_calls(code, &mut |builtin| {
            suspends |= brera_core::BUILTINS
                .get(builtin as usize)
                .is_some_and(|spec| spec.suspension != brera_core::BuiltinSuspension::Never);
        });
        suspends
    }

    pub(super) fn frame_initializer_pending(&self) -> bool {
        matches!(
            self.pending_expressions.last(),
            Some(PendingExpression::Values { machine, continuation, .. })
                if machine.call.is_none()
                    && matches!(continuation.as_ref(), ExpressionContinuation::FrameInitializer { .. })
        )
    }

    fn apply_initializer_value(
        &mut self,
        variable: VariableId,
        index: usize,
        value: Value,
        span: Span,
    ) -> Result<(), VmEvent> {
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            return Err(self.fault(
                "E_DIM_INITIALIZER_TARGET",
                "local initializer target is invalid",
                span,
            ));
        };
        if index >= layout.initial_values.len() {
            return Err(self.fault(
                "E_EXPR_STATE",
                "local initializer continuation has an invalid value count",
                span,
            ));
        }
        let type_matches = matches!(
            (layout.value_type, &value),
            (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
        );
        if !type_matches {
            return Err(self.fault(
                "E_DIM_INITIALIZER_TYPE",
                "declaration initializer has the wrong value type",
                layout.initializer_span,
            ));
        }
        let indices = if layout.dimensions.is_empty() {
            Vec::new()
        } else if let Some(indices) = unflatten_index(&layout.dimensions, index) {
            indices
        } else {
            return Ok(());
        };
        self.set_internal(variable, indices, value);
        Ok(())
    }

    pub(super) fn finish_frame_initializer(
        &mut self,
        mut call: FrameInitializationCall,
        variables: Vec<VariableId>,
        variable_index: usize,
        value_index: usize,
        mut values: Vec<Value>,
        span: Span,
    ) -> Option<VmEvent> {
        let Some(&variable) = variables.get(variable_index) else {
            self.restore_temporary_state(call.take_temporary_state());
            return Some(self.fault(
                "E_EXPR_STATE",
                "local initializer continuation has an invalid variable",
                span,
            ));
        };
        if values.len() != 1 {
            self.restore_temporary_state(call.take_temporary_state());
            return Some(self.fault(
                "E_EXPR_STATE",
                "local initializer continuation has an invalid value count",
                span,
            ));
        }
        if let Err(event) =
            self.apply_initializer_value(variable, value_index, values.pop().unwrap(), span)
        {
            self.restore_temporary_state(call.take_temporary_state());
            return Some(event);
        }
        let layout = &self.program.variable_layouts[variable as usize];
        if let Some(code) = layout.initial_values.get(value_index + 1).cloned() {
            let span = layout.initializer_span;
            let continuation = ExpressionContinuation::FrameInitializer {
                call,
                variables,
                variable_index,
                value_index: value_index + 1,
            };
            let machine = self.expression_machine(code.clone(), span, false);
            self.pending_expressions.push(PendingExpression::Values {
                machine,
                expressions: vec![code],
                next: 1,
                values: Vec::new(),
                continuation: Box::new(continuation),
                span,
            });
            return None;
        }
        let mut next_index = variable_index + 1;
        while let Some(&next_variable) = variables.get(next_index) {
            let Some(layout) = self
                .program
                .variable_layouts
                .get(next_variable as usize)
                .cloned()
            else {
                next_index += 1;
                continue;
            };
            if layout
                .initial_values
                .iter()
                .any(|code| self.initializer_suspends(code))
            {
                let continuation = ExpressionContinuation::FrameInitializer {
                    call,
                    variables,
                    variable_index: next_index,
                    value_index: 0,
                };
                let event = self.start_values_expression(
                    vec![layout.initial_values[0].clone()],
                    continuation,
                    layout.initializer_span,
                );
                return Some(event.unwrap_or(VmEvent::Yield));
            }
            if let Err(event) = self.initialize_variable(next_variable) {
                self.restore_temporary_state(call.take_temporary_state());
                return Some(event);
            }
            next_index += 1;
        }
        match call {
            FrameInitializationCall::Statement {
                function,
                values,
                tail,
                span,
                non_suspending_defaults,
                frame_state,
                temporary_state,
                reference_sources,
                tail_reference_sources,
            } => match self.finish_prepared_statement_call(
                function,
                values,
                tail,
                span,
                non_suspending_defaults,
                frame_state,
                temporary_state,
                reference_sources,
                tail_reference_sources,
            ) {
                Ok(event) => event,
                Err(event) => Some(event),
            },
            FrameInitializationCall::Expression {
                function,
                values,
                span,
                return_type,
                stop_depth,
                non_suspending_defaults,
                resume_after_host,
                frame_state,
                temporary_state,
                reference_sources,
            } => match self.finish_prepared_expression_call(
                function,
                values,
                span,
                return_type,
                stop_depth,
                non_suspending_defaults,
                frame_state,
                temporary_state,
                reference_sources,
            ) {
                Ok(result) => {
                    if !resume_after_host {
                        self.completed_expression_frame_call = Some(result);
                        Some(VmEvent::Yield)
                    } else {
                        let entry = self
                            .program
                            .function(function)
                            .map_or(0, |target| target.entry);
                        self.start_prepared_defaults(entry, result.2, span)
                    }
                }
                Err(event) => Some(event),
            },
            FrameInitializationCall::Dispatch {
                function,
                caller_function,
                frame_state,
                temporary_state,
                return_pc,
                event_dispatch,
                event_single,
                dispatch_remaining,
                dispatch_terminal,
                expression_return_type,
            } => {
                let Some(entry) = self.program.function(function).map(|target| target.entry) else {
                    return Some(self.fault("E_EVENT_CHAIN", "invalid event handler id", span));
                };
                self.call_stack.push(CallFrame {
                    return_pc,
                    function: caller_function,
                    frame_state,
                    temporary_state,
                    tail_reference_sources: Vec::new(),
                    event_dispatch,
                    event_single,
                    dispatch_remaining,
                    dispatch_terminal,
                    expression_return_type,
                });
                self.set_current_function(Some(function));
                self.pc = entry;
                None
            }
            FrameInitializationCall::Startup { function } => {
                let Some(entry) = self.program.function(function).map(|target| target.entry) else {
                    return Some(self.fault(
                        "E_SYSTEM_FUNCTION",
                        "invalid startup function id",
                        span,
                    ));
                };
                self.set_current_function(Some(function));
                self.pc = entry;
                None
            }
        }
    }

    pub(super) fn initialize_variable(&mut self, variable: VariableId) -> Result<(), VmEvent> {
        let Some(layout) = self
            .program
            .variable_layouts
            .get(variable as usize)
            .filter(|layout| !layout.initial_values.is_empty())
            .cloned()
        else {
            return Ok(());
        };
        for (index, code) in layout.initial_values.iter().enumerate() {
            let value = self.eval_non_suspending(
                code.clone(),
                layout.initializer_span,
                "declaration initializers cannot suspend execution",
            )?;
            let type_matches = matches!(
                (layout.value_type, &value),
                (ValueType::Integer, Value::Int(_)) | (ValueType::String, Value::Text(_))
            );
            if !type_matches {
                return Err(self.fault(
                    "E_DIM_INITIALIZER_TYPE",
                    "declaration initializer has the wrong value type",
                    layout.initializer_span,
                ));
            }
            let indices = if layout.dimensions.is_empty() {
                Vec::new()
            } else if let Some(indices) = unflatten_index(&layout.dimensions, index) {
                indices
            } else {
                continue;
            };
            self.set_internal(variable, indices, value);
        }
        Ok(())
    }

    pub(super) fn eval_non_suspending(
        &mut self,
        code: ExprCode,
        span: Span,
        suspension_message: &str,
    ) -> Result<Value, VmEvent> {
        let mut machine = self.expression_machine(code, span, false);
        match self.drive_expression(&mut machine, span) {
            Ok(ExpressionProgress::Complete(value)) => Ok(value),
            Ok(ExpressionProgress::Suspended(VmEvent::Fault { fault })) => {
                Err(VmEvent::Fault { fault })
            }
            Ok(ExpressionProgress::Suspended(_)) => {
                self.host_wait = None;
                Err(self.fault("E_EXPR_SUSPEND", suspension_message, span))
            }
            Ok(ExpressionProgress::Call { .. }) => Err(self.fault(
                "E_EXPR_CALL",
                "this expression context cannot call user functions",
                span,
            )),
            Err(event) => Err(event),
        }
    }

    pub(super) fn restore_frame_state(&mut self, states: Vec<FrameVariableState>) {
        self.restore_frame_state_inner(states, true);
    }

    fn restore_frame_state_unpruned(&mut self, states: Vec<FrameVariableState>) {
        self.restore_frame_state_inner(states, false);
    }

    fn restore_frame_state_inner(&mut self, states: Vec<FrameVariableState>, prune: bool) {
        let mut states = states;
        for mut state in states.drain(..) {
            if let Some(storage) = state.storage.take()
                && let Some(stored) = self.data.reference_storages.remove(&storage)
            {
                let variable = state.variable;
                state = stored.frame;
                state.variable = variable;
            }
            self.invalidate_array_find_cache(state.variable);
            if let Some(target) = state.reference {
                self.data.reference_bindings.insert(state.variable, target);
            } else if !self.data.reference_bindings.is_empty() {
                self.data.reference_bindings.remove(&state.variable);
            }
            if let Some(storage) = state.reference_storage {
                self.data
                    .reference_storage_bindings
                    .insert(state.variable, storage);
            } else if !self.data.reference_storage_bindings.is_empty() {
                self.data.reference_storage_bindings.remove(&state.variable);
            }
            if let Some(slot) = self.data.variables.get_mut(state.variable as usize) {
                *slot = state.scalar;
            }
            let mut was_dense = false;
            if let Some(slot) = self.data.dense_variables.get_mut(state.variable as usize) {
                let mut dirty_slot = self.data.dense_dirty.get_mut(state.variable as usize);
                let mut indices_slot = self
                    .data
                    .dense_dirty_indices
                    .get_mut(state.variable as usize);
                if state.dense_dirty_indices.is_none() {
                    state.dense_dirty_indices = state.dense_dirty.as_ref().map(|dirty| {
                        dirty
                            .iter()
                            .enumerate()
                            .filter_map(|(index, flag)| flag.then_some(index))
                            .collect()
                    });
                }
                let current = slot.take();
                was_dense = current.is_some();
                let current_dirty = dirty_slot.as_mut().and_then(|slot| slot.take());
                let current_indices = indices_slot.as_mut().and_then(|slot| slot.take());
                *slot = state.dense;
                if let Some(dirty_slot) = dirty_slot {
                    *dirty_slot = state.dense_dirty;
                }
                if let Some(indices_slot) = indices_slot {
                    *indices_slot = state.dense_dirty_indices;
                }
                if let Some(current) = current {
                    self.frame_dense_spares.insert(
                        state.variable,
                        (
                            current,
                            current_dirty.unwrap_or_default(),
                            current_indices.unwrap_or_default(),
                        ),
                    );
                }
            }
            if let Some(character) = self
                .program
                .variable_layouts
                .get(state.variable as usize)
                .filter(|layout| !layout.dimensions.is_empty())
                .map(|layout| layout.character)
            {
                if !was_dense {
                    self.take_sparse_variable(state.variable);
                }
                if !self.data.sparse_defaults.is_empty() {
                    if character {
                        self.data.sparse_defaults.remove_variable(state.variable);
                    } else {
                        self.data.sparse_defaults.remove_scope(state.variable, None);
                    }
                }
            }
            for (indices, value) in state.sparse {
                self.data
                    .indexed_variables
                    .insert(state.variable, indices, value);
                self.data.sparse_variable_ids.insert(state.variable);
            }
            for (indices, dimensions, value) in state.sparse_defaults {
                self.data
                    .sparse_defaults
                    .insert(state.variable, indices, dimensions, value);
            }
        }
        self.frame_state_spares.push(states);
        if prune {
            self.prune_reference_storages();
        }
    }
}
