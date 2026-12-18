use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

pub const MAX_EXPRESSION_DEPTH: usize = 96;

use smallvec::SmallVec;

use crate::{
    ArrayMultiSortExExpr, BUILTINS, BinaryOp, BuiltinFormSpec, BuiltinImplementation, BuiltinKind,
    BuiltinSpec, BuiltinValueType, DataTableRowPairsExpr, DataTableRowWriteExpr, Diagnostic,
    EnumerateFilesExpr, EnumerateNamesExpr, ExprCode, ExprOp, Function, HotkeyInstruction,
    InitialValue, Instruction, LinkedInitialVariable, MapGetKeysExpr, Program, Span, ValueType,
    VariableTarget,
};

pub fn verify(program: &Program) -> Vec<Diagnostic> {
    Verifier {
        program,
        diagnostics: Vec::new(),
        internal_types: HashMap::new(),
        utf16_strings: HashMap::new(),
        expression_depth: 0,
        expression_too_deep: false,
        expression_types: RefCell::new(HashMap::new()),
        mixed_addition: false,
        allow_runtime_ids: false,
    }
    .run()
}

/// Verifies a dynamic expression against available program metadata, deferring runtime-only IDs.
pub fn has_invalid_expression_type(
    program: &Program,
    code: &ExprCode,
    span: Span,
    mixed_addition: bool,
) -> bool {
    let mut verifier = Verifier {
        program,
        diagnostics: Vec::new(),
        internal_types: HashMap::new(),
        utf16_strings: HashMap::new(),
        expression_depth: 0,
        expression_too_deep: false,
        expression_types: RefCell::new(HashMap::new()),
        mixed_addition,
        allow_runtime_ids: true,
    };
    verifier.expression(code, span);
    !verifier.diagnostics.is_empty()
}

pub fn infer_expression_type(program: &Program, code: &ExprCode) -> Option<ValueType> {
    infer_expression_type_with(
        code,
        &|variable| {
            program
                .variable_layouts
                .get(variable as usize)
                .map(|layout| layout.value_type)
        },
        &|function| {
            program
                .functions
                .get(function as usize)
                .and_then(|function| function.return_type)
        },
    )
    .value_type
}

#[derive(Clone, Copy, Default)]
pub struct ExpressionTypeInfo {
    pub value_type: Option<ValueType>,
    pub invalid_binary: bool,
    pub nested_invalid_binary: bool,
    pub invalid_ternary: bool,
    pub invalid_integer_operand: bool,
}

pub fn infer_expression_type_with(
    code: &ExprCode,
    variable_type: &impl Fn(crate::VariableId) -> Option<ValueType>,
    function_type: &impl Fn(u32) -> Option<ValueType>,
) -> ExpressionTypeInfo {
    infer_expression_type_cached(
        code,
        variable_type,
        function_type,
        false,
        0,
        &mut HashMap::new(),
    )
}

fn infer_expression_type_cached(
    code: &ExprCode,
    variable_type: &impl Fn(crate::VariableId) -> Option<ValueType>,
    function_type: &impl Fn(u32) -> Option<ValueType>,
    mixed_addition: bool,
    depth: usize,
    cache: &mut HashMap<*const ExprCode, ExpressionTypeInfo>,
) -> ExpressionTypeInfo {
    if depth >= MAX_EXPRESSION_DEPTH {
        return ExpressionTypeInfo::default();
    }
    let key = code as *const ExprCode;
    if let Some(info) = cache.get(&key) {
        return *info;
    }
    fn builtin_type(builtin: u32) -> Option<ValueType> {
        let spec = BUILTINS.get(builtin as usize)?;
        let mut returns = spec
            .forms
            .iter()
            .filter_map(|form| builtin_value_type(form.returns));
        let first = returns.next()?;
        returns.all(|value| value == first).then_some(first)
    }

    let mut stack = SmallVec::<[Option<ValueType>; 8]>::new();
    let mut invalid_binary = false;
    let mut nested_invalid_binary = false;
    let mut invalid_ternary = false;
    let mut invalid_integer_operand = false;
    for op in code {
        let value_type = match op {
            ExprOp::Int(_) => Some(ValueType::Integer),
            ExprOp::String(_) | ExprOp::LiteralString(_) | ExprOp::Utf16String(_) => {
                Some(ValueType::String)
            }
            ExprOp::TranslateAll { .. } => {
                if stack.pop().is_none() {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                }
                Some(ValueType::String)
            }
            ExprOp::Load(variable) => variable_type(*variable),
            ExprOp::LoadIndexed(expression) => variable_type(expression.variable),
            ExprOp::Mutate(_) => Some(ValueType::Integer),
            ExprOp::Builtin(expression) => builtin_type(expression.builtin),
            ExprOp::BuiltinColorMatrix(expression) => builtin_type(expression.builtin),
            ExprOp::GetNum(_)
            | ExprOp::ArrayMultiSort(_)
            | ExprOp::ArrayMultiSortEx(_)
            | ExprOp::ArrayAggregate(_)
            | ExprOp::DataTableSelect(_)
            | ExprOp::DataTableColumnNames(_)
            | ExprOp::DataTableRowWrite(_)
            | ExprOp::DataTableRowPairs(_)
            | ExprOp::DataTableRowRemove(_)
            | ExprOp::XmlGet(_)
            | ExprOp::XmlSet(_)
            | ExprOp::XmlRemove(_)
            | ExprOp::XmlAdd(_)
            | ExprOp::XmlReplace(_)
            | ExprOp::RegexMatch(_)
            | ExprOp::ArrayCount(_)
            | ExprOp::CharacterFind(_)
            | ExprOp::ArrayFind(_)
            | ExprOp::DynamicVarSet(_)
            | ExprOp::EnumerateNames(_)
            | ExprOp::EnumerateFiles(_) => Some(ValueType::Integer),
            ExprOp::StringJoin(_)
            | ExprOp::MapGetKeys(_)
            | ExprOp::DataTableToXml(_)
            | ExprOp::Replace(_)
            | ExprOp::Format(_) => Some(ValueType::String),
            ExprOp::DynamicVariable(expression) => Some(match expression.operation {
                crate::DynamicVariableOperation::GetString => ValueType::String,
                crate::DynamicVariableOperation::GetInteger
                | crate::DynamicVariableOperation::Set => ValueType::Integer,
            }),
            ExprOp::DynamicMethod(expression) => Some(if expression.string_result {
                ValueType::String
            } else {
                ValueType::Integer
            }),
            ExprOp::Function(expression) => function_type(expression.function),
            ExprOp::LogicalAnd(right)
            | ExprOp::LogicalOr(right)
            | ExprOp::LogicalNand(right)
            | ExprOp::LogicalNor(right) => {
                let Some(left) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                let right = infer_expression_type_cached(
                    right,
                    variable_type,
                    function_type,
                    mixed_addition,
                    depth + 1,
                    cache,
                );
                invalid_integer_operand |= left == Some(ValueType::String)
                    || right.value_type == Some(ValueType::String)
                    || right.invalid_integer_operand;
                Some(ValueType::Integer)
            }
            ExprOp::Ternary(expression) => {
                let Some(condition) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                invalid_integer_operand |= condition == Some(ValueType::String);
                let yes = infer_expression_type_cached(
                    &expression.yes,
                    variable_type,
                    function_type,
                    mixed_addition,
                    depth + 1,
                    cache,
                );
                let no = infer_expression_type_cached(
                    &expression.no,
                    variable_type,
                    function_type,
                    mixed_addition,
                    depth + 1,
                    cache,
                );
                nested_invalid_binary |= yes.invalid_binary
                    || yes.nested_invalid_binary
                    || no.invalid_binary
                    || no.nested_invalid_binary;
                invalid_ternary |= yes.invalid_ternary || no.invalid_ternary;
                invalid_integer_operand |=
                    yes.invalid_integer_operand || no.invalid_integer_operand;
                if let (Some(yes), Some(no)) = (yes.value_type, no.value_type)
                    && yes != no
                {
                    invalid_ternary = true;
                }
                (yes.value_type == no.value_type)
                    .then_some(yes.value_type)
                    .flatten()
            }
            ExprOp::Unary(_) => {
                let Some(operand) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                invalid_integer_operand |= operand == Some(ValueType::String);
                Some(ValueType::Integer)
            }
            ExprOp::Binary(op) => {
                let Some(right) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                let Some(left) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                let value_type = if mixed_addition
                    && *op == BinaryOp::Add
                    && matches!(
                        (left, right),
                        (Some(ValueType::String), Some(ValueType::Integer))
                            | (Some(ValueType::Integer), Some(ValueType::String))
                    ) {
                    Some(ValueType::String)
                } else {
                    binary_type(*op, left, right)
                };
                invalid_binary |= left.is_some() && right.is_some() && value_type.is_none();
                value_type
            }
            ExprOp::BinaryRightFirst(expression) => {
                let Some(right) = stack.pop() else {
                    return ExpressionTypeInfo {
                        value_type: None,
                        invalid_binary,
                        nested_invalid_binary,
                        invalid_ternary,
                        invalid_integer_operand,
                    };
                };
                let left = infer_expression_type_cached(
                    &expression.left,
                    variable_type,
                    function_type,
                    mixed_addition,
                    depth + 1,
                    cache,
                );
                nested_invalid_binary |= left.invalid_binary || left.nested_invalid_binary;
                invalid_ternary |= left.invalid_ternary;
                invalid_integer_operand |= left.invalid_integer_operand;
                let value_type = binary_type(expression.operation, left.value_type, right);
                invalid_binary |=
                    left.value_type.is_some() && right.is_some() && value_type.is_none();
                value_type
            }
        };
        stack.push(value_type);
    }
    let info = ExpressionTypeInfo {
        value_type: (stack.len() == 1).then(|| stack.pop().flatten()).flatten(),
        invalid_binary,
        nested_invalid_binary,
        invalid_ternary,
        invalid_integer_operand,
    };
    cache.insert(key, info);
    info
}

struct Verifier<'a> {
    program: &'a Program,
    diagnostics: Vec<Diagnostic>,
    internal_types: HashMap<u32, Option<ValueType>>,
    utf16_strings: HashMap<u32, bool>,
    expression_depth: usize,
    expression_too_deep: bool,
    expression_types: RefCell<HashMap<*const ExprCode, ExpressionTypeInfo>>,
    mixed_addition: bool,
    allow_runtime_ids: bool,
}

impl Verifier<'_> {
    fn run(mut self) -> Vec<Diagnostic> {
        let source_order_valid = self.program.source_order.len() == self.program.sources.len()
            && self
                .program
                .source_order
                .iter()
                .collect::<HashSet<_>>()
                .len()
                == self.program.source_order.len();
        if !source_order_valid {
            self.error(
                "E_VERIFY_SOURCE_ORDER",
                "source order metadata must match the source table and contain unique indices",
                Span::default(),
            );
        }
        if !self
            .program
            .translations
            .has_valid_source_contexts(self.program.sources.len())
        {
            self.error(
                "E_VERIFY_TRANSLATION_CONTEXT",
                "translation contexts must be sorted, unique, and reference a valid source line",
                Span::default(),
            );
        }
        if let Some(entry) = self.program.entry {
            self.function(entry, Span::default());
            if let Some(function) = self.program.functions.get(entry as usize)
                && !function.callable
            {
                self.error(
                    "E_VERIFY_ENTRY_CALLABLE",
                    format!("entry function {} is not callable", function.name),
                    function.span,
                );
            }
        }
        if let Some(hotkey) = &self.program.hotkey {
            for (index, instruction) in hotkey.code.iter().enumerate() {
                let span = match instruction {
                    HotkeyInstruction::JumpIfFalse { span, .. }
                    | HotkeyInstruction::Return { span, .. } => *span,
                };
                self.span(span);
                let HotkeyInstruction::JumpIfFalse { target, span, .. } = instruction else {
                    continue;
                };
                if *target as usize <= index || *target as usize > hotkey.code.len() {
                    self.error(
                        "E_VERIFY_HOTKEY_JUMP",
                        format!("hotkey instruction {index} has invalid jump target {target}"),
                        *span,
                    );
                }
            }
        }
        if self.program.variables.len() != self.program.variable_layouts.len() {
            self.error(
                "E_VERIFY_VARIABLE_LAYOUTS",
                "variable and layout table lengths differ",
                Span::default(),
            );
        }
        let mut next_entry = 0_u32;
        let mut temporary_owners = HashMap::new();
        let mut public_variable_keys: Option<HashSet<String>> = None;
        for (index, function) in self.program.functions.iter().enumerate() {
            let span = self.function_span(function);
            if function.id as usize != index {
                self.error(
                    "E_VERIFY_FUNCTION_ID",
                    format!(
                        "function {} has non-dense id {}",
                        function.name, function.id
                    ),
                    span,
                );
            }
            if function.entry != next_entry
                || function.entry >= function.end
                || function.end as usize > self.program.code.len()
            {
                self.error(
                    "E_VERIFY_FUNCTION_RANGE",
                    format!(
                        "function {} has invalid bytecode range {}..{}",
                        function.name, function.entry, function.end
                    ),
                    span,
                );
                continue;
            }
            next_entry = function.end;
            if !function.callable {
                continue;
            }
            for parameter in function.parameters.iter() {
                let Some(layout) = self
                    .program
                    .variable_layouts
                    .get(parameter.target.variable as usize)
                else {
                    self.target(&parameter.target, span);
                    continue;
                };
                let reference = layout.reference;
                if layout.constant || layout.computed != crate::ComputedVariable::None {
                    self.error(
                        "E_VERIFY_PARAMETER_TARGET",
                        "function parameter must target a mutable variable",
                        span,
                    );
                }
                if reference {
                    self.target(&parameter.target, span);
                } else {
                    self.assignment_target(&parameter.target, span);
                }
                if reference && !parameter.target.indices.is_empty() {
                    self.error(
                        "E_VERIFY_REF_PARAMETER_TARGET",
                        "reference parameter must target an entire local variable",
                        span,
                    );
                }
                if reference && parameter.default.is_some() {
                    self.error(
                        "E_VERIFY_REF_PARAMETER_DEFAULT",
                        "reference parameter cannot have a default value",
                        span,
                    );
                }
                if let Some(default) = &parameter.default {
                    self.expression(default, span);
                    self.value_type(
                        default,
                        self.target_type(&parameter.target),
                        "E_VERIFY_PARAMETER_TYPE",
                        "parameter default does not match its target type",
                        span,
                    );
                }
            }
            for variable in &function.local_variables {
                self.variable(*variable, span);
            }
            for variable in &function.temporary_variables {
                self.variable(*variable, span);
                if temporary_owners.insert(*variable, function.id).is_some()
                    || function.local_variables.contains(variable)
                    || self
                        .program
                        .variables
                        .get(*variable as usize)
                        .and_then(|name| crate::temporary_owner(name))
                        .is_none_or(|owner| owner != function.id)
                    || self
                        .program
                        .variable_layouts
                        .get(*variable as usize)
                        .is_none_or(|layout| {
                            !layout.dynamic
                                || layout.reference
                                || layout.constant
                                || layout.global
                                || layout.character
                                || !layout.dimensions.is_empty()
                        })
                {
                    self.error(
                        "E_VERIFY_TEMPORARY",
                        "function has invalid temporary variable metadata",
                        span,
                    );
                }
            }
            if function.local_names.len() != function.local_variables.len() {
                self.error(
                    "E_VERIFY_LOCAL_SYMBOLS",
                    format!(
                        "function {} has malformed local symbol metadata",
                        function.name
                    ),
                    span,
                );
            }
            if !function
                .labels
                .windows(2)
                .all(|pair| pair[0].name < pair[1].name)
            {
                self.error(
                    "E_VERIFY_LABELS",
                    format!(
                        "function {} has malformed local label metadata",
                        function.name
                    ),
                    span,
                );
            }
            for label in &function.labels {
                self.jump(label.target, function, span);
            }
            let mut used_temporaries = HashSet::new();
            let mut has_fault = false;
            for instruction in self
                .program
                .code
                .iter_range(function.entry as usize..function.end as usize)
            {
                let referenced = match instruction {
                    Instruction::SelectDispatch(value) => [Some(value.variable), None],
                    Instruction::ValidateCase { variable, .. } => [Some(*variable), None],
                    Instruction::JumpIfLoopEnd(value) => {
                        [Some(value.end.variable), Some(value.step.variable)]
                    }
                    Instruction::Fault(_) => {
                        has_fault = true;
                        [None, None]
                    }
                    _ => [None, None],
                };
                for variable in referenced.into_iter().flatten() {
                    used_temporaries.insert(variable);
                    if temporary_owners.get(&variable) == Some(&function.id) {
                        continue;
                    }
                    let Some(name) = self.program.variables.get(variable as usize) else {
                        continue;
                    };
                    let Some(owner) = crate::temporary_owner(name) else {
                        continue;
                    };
                    let declared = function.local_variables.contains(&variable)
                        || (!name.contains('\0')
                            && public_variable_keys
                                .get_or_insert_with(|| {
                                    self.program
                                        .public_variable_names
                                        .iter()
                                        .map(|candidate| {
                                            self.program.project_config.variable_name_key(candidate)
                                        })
                                        .collect()
                                })
                                .contains(name));
                    if !declared
                        && self
                            .program
                            .variable_layouts
                            .get(variable as usize)
                            .is_some_and(|layout| layout.dynamic)
                    {
                        self.error(
                            "E_VERIFY_TEMPORARY",
                            format!(
                                "function {} has missing or foreign temporary metadata for owner {owner}",
                                function.name
                            ),
                            instruction.span(),
                        );
                    }
                }
                self.instruction(instruction, function);
            }
            if !has_fault
                && function
                    .temporary_variables
                    .iter()
                    .any(|variable| !used_temporaries.contains(variable))
            {
                self.error(
                    "E_VERIFY_TEMPORARY",
                    "function has unused temporary variable metadata",
                    span,
                );
            }
        }
        if next_entry as usize != self.program.code.len() {
            self.error(
                "E_VERIFY_CODE_OWNERSHIP",
                "bytecode exists outside function ranges",
                Span::default(),
            );
        }
        if self.program.dispatch_chains.len() != self.program.functions.len() {
            self.error(
                "E_VERIFY_DISPATCH_CHAIN",
                "dispatch chain table must contain one entry per function",
                Span::default(),
            );
        }
        let mut event_chain_owners = HashSet::new();
        for representative in 0..self.program.dispatch_chains.len() {
            let chain_len = self.program.dispatch_chains[representative].len();
            if chain_len == 0 {
                continue;
            }
            let Some(representative_function) = self.program.functions.get(representative) else {
                self.error(
                    "E_VERIFY_DISPATCH_CHAIN",
                    format!("dispatch chain has invalid representative {representative}"),
                    Span::default(),
                );
                continue;
            };
            let representative_is_event = representative_function.event;
            let representative_name = representative_function.name.clone();
            let representative_key = self.program.project_config.function_name_key(
                if representative_function.source_name.is_empty() {
                    &representative_function.name
                } else {
                    &representative_function.source_name
                },
            );
            if representative_is_event {
                event_chain_owners.insert(representative_key.clone());
                if !representative_function.callable {
                    self.error(
                        "E_VERIFY_DISPATCH_CALLABLE",
                        format!(
                            "event dispatch chain for {representative_name} has a non-callable representative"
                        ),
                        representative_function.span,
                    );
                }
            }
            let mut previous_stage = false;
            let mut member_count = 0;
            for position in 0..chain_len {
                let function = self.program.dispatch_chains[representative][position];
                if function == crate::DISPATCH_STAGE {
                    if !representative_is_event
                        || position == 0
                        || position + 1 == chain_len
                        || previous_stage
                    {
                        self.error(
                            "E_VERIFY_DISPATCH_CHAIN",
                            format!(
                                "dispatch chain for {representative_name} has an invalid stage marker"
                            ),
                            Span::default(),
                        );
                    }
                    previous_stage = true;
                    continue;
                }
                previous_stage = false;
                member_count += 1;
                self.function(function, Span::default());
                let Some((member_callable, member_event, member_name, member_span, member_key)) =
                    self.program.functions.get(function as usize).map(|member| {
                        (
                            member.callable,
                            member.event,
                            member.name.clone(),
                            member.span,
                            self.program.project_config.function_name_key(
                                if member.source_name.is_empty() {
                                    &member.name
                                } else {
                                    &member.source_name
                                },
                            ),
                        )
                    })
                else {
                    continue;
                };
                if !member_callable {
                    self.error(
                        "E_VERIFY_DISPATCH_CALLABLE",
                        format!(
                            "dispatch chain references non-callable function {}",
                            member_name
                        ),
                        member_span,
                    );
                }
                if representative_is_event && !member_event {
                    self.error(
                        "E_VERIFY_DISPATCH_EVENT",
                        format!(
                            "event dispatch chain for {representative_name} references non-event function {}",
                            member_name
                        ),
                        member_span,
                    );
                } else if representative_is_event && member_key != representative_key {
                    self.error(
                        "E_VERIFY_DISPATCH_EVENT",
                        format!(
                            "event dispatch chain for {representative_name} references another event group member {member_name}"
                        ),
                        member_span,
                    );
                } else if !representative_is_event
                    && (member_event || function != representative as crate::FunctionId)
                {
                    self.error(
                        "E_VERIFY_DISPATCH_CHAIN",
                        format!(
                            "ordinary dispatch chain for {representative_name} must contain only its representative"
                        ),
                        member_span,
                    );
                }
            }
            if member_count == 0 {
                self.error(
                    "E_VERIFY_DISPATCH_CHAIN",
                    format!("dispatch chain for {representative_name} has no function members"),
                    Span::default(),
                );
            }
        }
        for (representative, function) in self.program.functions.iter().enumerate() {
            if !function.callable || !function.event {
                continue;
            }
            let Some(chain) = self.program.dispatch_chains.get(representative) else {
                continue;
            };
            if !chain.is_empty() {
                continue;
            }
            let key =
                self.program
                    .project_config
                    .function_name_key(if function.source_name.is_empty() {
                        &function.name
                    } else {
                        &function.source_name
                    });
            if !event_chain_owners.contains(&key) {
                self.error(
                    "E_VERIFY_DISPATCH_CHAIN",
                    format!(
                        "callable event function {} has no dispatch chain",
                        function.name
                    ),
                    function.span,
                );
            }
        }
        for initial in &self.program.initial_variables {
            self.initial_value(initial, false);
        }
        for template in &self.program.character_templates {
            for value in &template.values {
                self.initial_value(value, true);
            }
        }
        let program = self.program;
        let mut layout_verifier = Verifier {
            program,
            diagnostics: Vec::new(),
            internal_types: HashMap::new(),
            utf16_strings: std::mem::take(&mut self.utf16_strings),
            expression_depth: 0,
            expression_too_deep: false,
            expression_types: RefCell::new(HashMap::new()),
            mixed_addition: false,
            allow_runtime_ids: false,
        };
        let local_variables = program
            .functions
            .iter()
            .flat_map(|function| function.local_variables.iter().copied())
            .collect::<HashSet<_>>();
        let callable_local_variables = program
            .functions
            .iter()
            .filter(|function| function.callable)
            .flat_map(|function| function.local_variables.iter().copied())
            .collect::<HashSet<_>>();
        for (variable, layout) in program.variable_layouts.iter().enumerate() {
            if layout.initial_values.is_empty() {
                continue;
            }
            if local_variables.contains(&(variable as u32))
                && !callable_local_variables.contains(&(variable as u32))
            {
                continue;
            }
            for value in &layout.initial_values {
                layout_verifier.expression(value, layout.initializer_span);
                layout_verifier.value_type(
                    value,
                    Some(layout.value_type),
                    "E_DIM_INITIALIZER_TYPE",
                    "initializer has the wrong value type",
                    layout.initializer_span,
                );
            }
        }
        self.utf16_strings = layout_verifier.utf16_strings;
        self.diagnostics.extend(layout_verifier.diagnostics);
        for name in &self.program.index_names {
            self.variable(name.variable, Span::default());
        }
        {
            let provenance = &self.program.index_name_provenance;
            let mut invalid = provenance.primary.windows(2).any(|pair| {
                (pair[0].variable, &pair[0].name, pair[0].dimension)
                    >= (pair[1].variable, &pair[1].name, pair[1].dimension)
            });
            for name in &provenance.primary {
                self.variable(name.variable, Span::default());
                invalid |= name.name.is_empty() || name.index < 0;
                if let Some(layout) = self.program.variable_layouts.get(name.variable as usize) {
                    let dimension = name.dimension.checked_sub(u32::from(layout.character));
                    invalid |= dimension
                        .is_none_or(|dimension| dimension as usize >= layout.dimensions.len());
                }
            }
            invalid |= provenance
                .erd
                .windows(2)
                .any(|pair| pair[0].name >= pair[1].name);
            for dictionary in &provenance.erd {
                invalid |= dictionary.name.is_empty()
                    || dictionary
                        .entries
                        .windows(2)
                        .any(|pair| pair[0].name >= pair[1].name)
                    || dictionary
                        .entries
                        .iter()
                        .any(|entry| entry.name.is_empty() || entry.index < 0);
            }
            if invalid {
                self.diagnostics.push(Diagnostic::error(
                    "E_INDEX_NAME_PROVENANCE",
                    "invalid index-name provenance",
                    Span::default(),
                ));
            }
        }
        self.diagnostics
    }

    fn initial_value(&mut self, initial: &LinkedInitialVariable, character_template: bool) {
        let span = Span::default();
        self.variable(initial.variable, span);
        let Some(layout) = self.program.variable_layouts.get(initial.variable as usize) else {
            return;
        };
        let value_type = layout.value_type;
        let character = layout.character;
        let dynamic = layout.dynamic;
        let dimensions = layout.dimensions.clone();
        let actual_type = match initial.value {
            InitialValue::Int(_) => ValueType::Integer,
            InitialValue::String(_) => ValueType::String,
        };
        if actual_type != value_type {
            self.error(
                "E_VERIFY_INITIAL_TYPE",
                format!(
                    "initial value for variable {} is {actual_type:?}, expected {value_type:?}",
                    initial.variable
                ),
                span,
            );
        }
        if character_template && !character {
            self.error(
                "E_VERIFY_TEMPLATE_VARIABLE",
                format!(
                    "character template value targets non-character variable {}",
                    initial.variable
                ),
                span,
            );
        } else if !character_template && character {
            self.error(
                "E_VERIFY_INITIAL_CHARACTER",
                format!(
                    "global initial value targets character variable {} without a character coordinate",
                    initial.variable
                ),
                span,
            );
        }
        if initial.indices.iter().any(|index| *index < 0) {
            self.error(
                "E_VERIFY_INITIAL_INDEX",
                format!(
                    "initial value for variable {} has a negative index",
                    initial.variable
                ),
                span,
            );
        }
        let known_layout = !dynamic || !dimensions.is_empty();
        let invalid_rank = if character_template {
            initial.indices.len() != dimensions.len()
        } else {
            initial.indices.len() > dimensions.len()
        };
        if known_layout && invalid_rank {
            self.error(
                "E_VERIFY_INITIAL_RANK",
                format!(
                    "initial value for variable {} has rank {}, expected {}",
                    initial.variable,
                    initial.indices.len(),
                    dimensions.len()
                ),
                span,
            );
            return;
        }
        if known_layout
            && initial
                .indices
                .iter()
                .zip(&dimensions)
                .any(|(index, dimension)| {
                    u32::try_from(*index).map_or(true, |index| index >= *dimension)
                })
        {
            self.error(
                "E_VERIFY_INITIAL_RANGE",
                format!(
                    "initial value for variable {} is outside its layout",
                    initial.variable
                ),
                span,
            );
        }
    }

    fn instruction(&mut self, instruction: &Instruction, function: &Function) {
        let span = instruction.span();
        self.span(span);
        if let Instruction::TrackBuiltin { builtin, .. } = instruction {
            if BUILTINS.get(*builtin as usize).is_none() {
                self.error(
                    "E_VERIFY_BUILTIN_ID",
                    format!("tracked builtin id {builtin} is invalid"),
                    span,
                );
            }
            return;
        }
        match instruction {
            Instruction::Print {
                value, value_type, ..
            } => {
                self.expression(value, span);
                if let Some(value_type) = value_type {
                    self.value_type(
                        value,
                        Some(*value_type),
                        "E_PRINT_TYPE",
                        "PRINT argument has the wrong value type",
                        span,
                    );
                }
            }
            Instruction::DebugPrint { value, .. } => self.expression(value, span),
            Instruction::PrintValues { values, .. } => self.expressions(values, span),
            Instruction::ReuseLine { value, .. }
            | Instruction::Throw { value, .. }
            | Instruction::SkipDisplay { value, .. }
            | Instruction::MessageSkip { value, .. } => self.expression(value, span),
            Instruction::FontStyle { value, .. } => {
                self.expression(value, span);
                self.value_type(
                    value,
                    Some(ValueType::Integer),
                    "E_FONTSTYLE_TYPE",
                    "FONTSTYLE requires an integer",
                    span,
                );
            }
            Instruction::ForceKana { mode, .. } => {
                self.expression(mode, span);
                self.value_type(
                    mode,
                    Some(ValueType::Integer),
                    "E_FORCEKANA_TYPE",
                    "FORCEKANA mode must be an integer",
                    span,
                );
            }
            Instruction::Assert { condition, .. } => self.expression(condition, span),
            Instruction::PrintSingle {
                values, value_type, ..
            } => {
                self.expressions(values, span);
                if let Some(value_type) = value_type {
                    for value in values {
                        self.value_type(
                            value,
                            Some(*value_type),
                            "E_PRINT_TYPE",
                            "PRINTSINGLE argument has the wrong value type",
                            span,
                        );
                    }
                }
            }
            Instruction::PrintData(value) => {
                if let Some(target) = &value.target {
                    self.assignment_target(target, span);
                    if self.target_type(target) != Some(ValueType::Integer) {
                        self.error(
                            "E_PRINTDATA_TARGET_TYPE",
                            "PRINTDATA selection target must be an integer variable",
                            span,
                        );
                    }
                }
                for choice in &value.choices {
                    self.expressions(choice, span);
                }
            }
            Instruction::StringData(value) => {
                self.assignment_target(&value.target, span);
                if self.target_type(&value.target) != Some(ValueType::String) {
                    self.error(
                        "E_STRDATA_TARGET_TYPE",
                        "STRDATA target must be a string variable",
                        span,
                    );
                }
                for choice in &value.choices {
                    self.expressions(choice, span);
                }
            }
            Instruction::PrintButton(value) => {
                self.expression(&value.label, span);
                self.expression(&value.value, span);
            }
            Instruction::HtmlPrint(instruction) => {
                self.expression(&instruction.value, span);
                self.optional_expression(&instruction.to_buffer, span);
                self.value_type(
                    &instruction.value,
                    Some(ValueType::String),
                    "E_HTML_PRINT_VALUE_TYPE",
                    "HTML_PRINT value must be a string",
                    span,
                );
                if let Some(to_buffer) = &instruction.to_buffer {
                    self.value_type(
                        to_buffer,
                        Some(ValueType::Integer),
                        "E_HTML_PRINT_BUFFER_TYPE",
                        "HTML_PRINT print-buffer flag must be an integer",
                        span,
                    );
                }
            }
            Instruction::HtmlPrintIsland { value, .. } => {
                self.expression(value, span);
                self.value_type(
                    value,
                    Some(ValueType::String),
                    "E_HTML_PRINT_ISLAND_VALUE_TYPE",
                    "HTML_PRINT_ISLAND value must be a string",
                    span,
                );
            }
            Instruction::HtmlPrintIslandClear { .. } => {}
            Instruction::Tooltip {
                command, arguments, ..
            } => {
                self.expressions(arguments, span);
                let expected = if *command == crate::TooltipCommand::SetColor {
                    2
                } else {
                    1
                };
                if arguments.len() != expected {
                    self.error(
                        "E_TOOLTIP_LAYOUT",
                        "tooltip command has an invalid compiled argument layout",
                        span,
                    );
                }
                for argument in arguments {
                    let expected_type = if *command == crate::TooltipCommand::SetFont {
                        ValueType::String
                    } else {
                        ValueType::Integer
                    };
                    self.value_type(
                        argument,
                        Some(expected_type),
                        "E_TOOLTIP_TYPE",
                        "tooltip command argument has an invalid type",
                        span,
                    );
                }
            }
            Instruction::PrintImage(value) => {
                self.expressions(&value.values, span);
                if value.values.len() != value.pixels.len()
                    || !(1..=6).contains(&value.values.len())
                {
                    self.error(
                        "E_PRINT_IMG_LAYOUT",
                        "PRINT_IMG has an invalid compiled argument layout",
                        span,
                    );
                }
                if let Some(value) = value.values.first() {
                    self.value_type(
                        value,
                        Some(ValueType::String),
                        "E_PRINT_IMG_NAME_TYPE",
                        "PRINT_IMG sprite name must be a string",
                        span,
                    );
                }
            }
            Instruction::PrintShape { kind, values, .. } => {
                for value in values {
                    self.expression(&value.value, span);
                    self.value_type(
                        &value.value,
                        Some(ValueType::Integer),
                        "E_PRINT_SHAPE_VALUE_TYPE",
                        "PRINT shape arguments must be integers",
                        span,
                    );
                }
                let valid = match kind {
                    crate::PrintShape::Rectangle => matches!(values.len(), 1 | 4),
                    crate::PrintShape::Space => values.len() == 1,
                };
                if !valid {
                    self.error(
                        "E_PRINT_SHAPE_LAYOUT",
                        "PRINT shape has an invalid compiled argument layout",
                        span,
                    );
                }
            }
            Instruction::PrintStatus { character, .. } => {
                self.optional_expression(character, span);
                if let Some(character) = character {
                    self.value_type(
                        character,
                        Some(ValueType::Integer),
                        "E_PRINT_STATUS_TYPE",
                        "character status output requires an integer slot",
                        span,
                    );
                }
            }
            Instruction::SetFont { value, .. } => {
                self.optional_expression(value, span);
                if let Some(value) = value {
                    self.value_type(
                        value,
                        Some(ValueType::String),
                        "E_SETFONT_TYPE",
                        "SETFONT requires a string",
                        span,
                    );
                }
            }
            Instruction::Await { timeout: value, .. } | Instruction::DrawLine { value, .. } => {
                self.optional_expression(value, span)
            }
            Instruction::Alignment { .. }
            | Instruction::BreakButton { .. }
            | Instruction::InputAny { .. }
            | Instruction::Wait { .. }
            | Instruction::SetNamedColor { .. }
            | Instruction::ResetColor { .. }
            | Instruction::ResetGlobal { .. }
            | Instruction::ResetData { .. }
            | Instruction::Restart { .. }
            | Instruction::Quit { .. }
            | Instruction::NoSkip { .. }
            | Instruction::TextBox { .. }
            | Instruction::Yield { .. }
            | Instruction::Halt { .. } => {}
            Instruction::Set(value) => {
                self.assignment_target(&value.target, span);
                self.expression(&value.value, span);
                self.value_type(
                    &value.value,
                    self.target_type(&value.target),
                    "E_VERIFY_ASSIGN_TYPE",
                    "assignment value does not match its target type",
                    span,
                );
            }
            Instruction::Add(value) => {
                self.assignment_target(&value.target, span);
                self.expression(&value.value, span);
                self.value_type(
                    &value.value,
                    Some(ValueType::Integer),
                    "E_VERIFY_ADD_TYPE",
                    "increment value must be an integer",
                    span,
                );
                if self.target_type(&value.target) != Some(ValueType::Integer) {
                    self.error(
                        "E_VERIFY_ADD_TARGET_TYPE",
                        "increment target must be an integer variable",
                        span,
                    );
                }
            }
            Instruction::Update(value) => {
                self.assignment_target(&value.target, span);
                self.expression(&value.value, span);
                if let (Some(left), Some(right)) = (
                    self.target_type(&value.target),
                    self.expression_type(&value.value),
                ) && binary_type(value.operation, Some(left), Some(right)) != Some(left)
                {
                    self.error(
                        "E_VERIFY_ASSIGN_TYPE",
                        "assignment operator operands have incompatible types",
                        span,
                    );
                }
            }
            Instruction::SetInternal {
                variable, value, ..
            } => {
                self.variable(*variable, span);
                self.expression(value, span);
                self.internal_types
                    .insert(*variable, self.expression_type(value));
            }
            Instruction::SelectDispatch(value) => {
                self.variable(value.variable, span);
                self.jump(value.fallback, function, span);
                if !value
                    .integers
                    .windows(2)
                    .all(|pair| pair[0].value < pair[1].value)
                {
                    self.error(
                        "E_VERIFY_SELECT_INTEGER_CASES",
                        "SELECTCASE integer dispatch cases must be strictly sorted",
                        span,
                    );
                }
                for case in &value.integers {
                    self.jump(case.target, function, span);
                }
                let mut previous = None;
                for case in &value.strings {
                    let Some(current) = self.program.strings.get(case.value as usize) else {
                        self.error(
                            "E_VERIFY_STRING_ID",
                            format!("invalid SELECTCASE string id {}", case.value),
                            span,
                        );
                        self.jump(case.target, function, span);
                        continue;
                    };
                    if previous
                        .is_some_and(|previous| self.program.strings[previous as usize] >= *current)
                    {
                        self.error(
                            "E_VERIFY_SELECT_STRING_CASES",
                            "SELECTCASE string dispatch cases must be strictly sorted",
                            span,
                        );
                    }
                    previous = Some(case.value);
                    self.jump(case.target, function, span);
                }
            }
            Instruction::ValidateCase {
                variable, values, ..
            } => {
                self.variable(*variable, span);
                self.expressions(values, span);
                if let Some(Some(expected)) = self.internal_types.get(variable).copied() {
                    for value in values {
                        if let Some(actual) = self.expression_type(value)
                            && actual != expected
                        {
                            self.error(
                                "E_CASE_TYPE",
                                format!(
                                    "CASE value is {actual:?}, expected {expected:?} from SELECTCASE"
                                ),
                                span,
                            );
                        }
                    }
                }
            }
            Instruction::ResetStain { character, .. } => {
                self.expression(character, span);
                self.value_type(
                    character,
                    Some(ValueType::Integer),
                    "E_RESET_STAIN_TYPE",
                    "RESET_STAIN character slot must be an integer",
                    span,
                );
            }
            Instruction::DeclareDynamic {
                variable, value, ..
            } => {
                self.variable(*variable, span);
                self.optional_expression(value, span);
                if let Some(layout) = self.program.variable_layouts.get(*variable as usize) {
                    if !layout.dynamic || layout.constant || layout.reference || layout.character {
                        self.error(
                            "E_VERIFY_DYNAMIC_DECLARATION",
                            "dynamic declaration target has an invalid layout",
                            span,
                        );
                    }
                    if let Some(value) = value {
                        self.value_type(
                            value,
                            Some(layout.value_type),
                            "E_DYNAMIC_DECLARATION_TYPE",
                            "dynamic initializer does not match its variable type",
                            span,
                        );
                    }
                }
            }
            Instruction::InitializeLocal {
                variable, values, ..
            } => {
                self.variable(*variable, span);
                self.expressions(values, span);
                if let Some(layout) = self.program.variable_layouts.get(*variable as usize) {
                    if layout.constant || layout.reference || layout.character {
                        self.error(
                            "E_VERIFY_LOCAL_INITIALIZER",
                            "local initializer target has an invalid layout",
                            span,
                        );
                    }
                    for value in values {
                        self.value_type(
                            value,
                            Some(layout.value_type),
                            "E_DIM_INITIALIZER_TYPE",
                            "local initializer does not match its variable type",
                            span,
                        );
                    }
                }
            }
            Instruction::SetMany(value) => {
                self.assignment_target(&value.target, span);
                self.expressions(&value.values, span);
                let target_type = self.target_type(&value.target);
                for expression in &value.values {
                    self.value_type(
                        expression,
                        target_type,
                        "E_VERIFY_ASSIGN_TYPE",
                        "assignment value does not match its target type",
                        span,
                    );
                }
            }
            Instruction::DataTableColumnOptions(value) => {
                let crate::DataTableColumnOptionsInstruction {
                    table,
                    column,
                    defaults,
                    ..
                } = value.as_ref();
                self.expression(table, span);
                self.expression(column, span);
                self.expressions(defaults, span);
                self.value_type(
                    table,
                    Some(ValueType::String),
                    "E_DT_OPTIONS_TYPE",
                    "DT_COLUMN_OPTIONS table name must be a string",
                    span,
                );
                self.value_type(
                    column,
                    Some(ValueType::String),
                    "E_DT_OPTIONS_TYPE",
                    "DT_COLUMN_OPTIONS column name must be a string",
                    span,
                );
            }
            Instruction::Times(value) => {
                self.assignment_target(&value.target, span);
                self.expression(&value.numerator, span);
                if value.denominator <= 0 {
                    self.error(
                        "E_VERIFY_TIMES_DENOMINATOR",
                        "TIMES denominator must be positive",
                        span,
                    );
                }
                if value
                    .static_factor
                    .is_some_and(|factor| !f64::from_bits(factor).is_finite())
                {
                    self.error("E_TIMES_FACTOR", "TIMES static factor must be finite", span);
                }
                if let Some(layout) = self
                    .program
                    .variable_layouts
                    .get(value.target.variable as usize)
                    && (layout.value_type != ValueType::Integer || layout.constant)
                {
                    self.error(
                        "E_TIMES_TARGET",
                        "TIMES target must be a mutable integer variable",
                        span,
                    );
                }
            }
            Instruction::VarSet(value) => {
                let crate::VarSetInstruction {
                    target,
                    value,
                    start,
                    end,
                    ..
                } = value.as_ref();
                self.target(target, span);
                self.optional_expression(value, span);
                self.optional_expression(start, span);
                self.optional_expression(end, span);
                let layout = self.program.variable_layouts.get(target.variable as usize);
                if layout.is_some_and(|layout| layout.constant) {
                    self.error("E_VARSET_CONST", "VARSET target must be mutable", span);
                }
                if let Some(value) = value {
                    self.value_type(
                        value,
                        layout.map(|layout| layout.value_type),
                        "E_VARSET_VALUE_TYPE",
                        "VARSET value does not match its target type",
                        span,
                    );
                }
                if let Some(start) = start {
                    self.value_type(
                        start,
                        Some(ValueType::Integer),
                        "E_VARSET_RANGE_TYPE",
                        "VARSET start must be an integer",
                        span,
                    );
                }
                if let Some(end) = end {
                    self.value_type(
                        end,
                        Some(ValueType::Integer),
                        "E_VARSET_RANGE_TYPE",
                        "VARSET end must be an integer",
                        span,
                    );
                }
                if layout.is_some_and(|layout| layout.dimensions.is_empty())
                    && (start.is_some() || end.is_some())
                {
                    self.error(
                        "E_VARSET_SCALAR_RANGE",
                        "scalar VARSET does not accept start or end",
                        span,
                    );
                }
            }
            Instruction::CharacterVarSet(value) => {
                let crate::CharacterVarSetInstruction {
                    variable,
                    index,
                    value,
                    start,
                    end,
                    ..
                } = value.as_ref();
                self.variable(*variable, span);
                self.expression(index, span);
                self.optional_expression(value, span);
                self.optional_expression(start, span);
                self.optional_expression(end, span);
                let layout = self.program.variable_layouts.get(*variable as usize);
                if layout.is_none_or(|layout| {
                    !layout.character
                        || layout.constant
                        || layout.computed != crate::ComputedVariable::None
                        || layout.dimensions.len() > 1
                }) {
                    self.error(
                        "E_CVARSET_TARGET",
                        "CVARSET requires a mutable scalar or one-dimensional character variable",
                        span,
                    );
                }
                if let (Some(value), Some(layout)) = (value, layout) {
                    self.value_type(
                        value,
                        Some(layout.value_type),
                        "E_CVARSET_VALUE_TYPE",
                        "CVARSET value type does not match its variable",
                        span,
                    );
                }
                for range in [start, end].into_iter().flatten() {
                    self.value_type(
                        range,
                        Some(ValueType::Integer),
                        "E_CVARSET_RANGE_TYPE",
                        "CVARSET range arguments must be integers",
                        span,
                    );
                }
            }
            Instruction::SaveData(value) => {
                self.expression(&value.slot, span);
                self.expression(&value.description, span);
                self.value_type(
                    &value.slot,
                    Some(crate::ValueType::Integer),
                    "E_SAVEDATA_SLOT_TYPE",
                    "SAVEDATA slot must be an integer",
                    span,
                );
                self.value_type(
                    &value.description,
                    Some(crate::ValueType::String),
                    "E_SAVEDATA_DESCRIPTION_TYPE",
                    "SAVEDATA description must be a string",
                    span,
                );
            }
            Instruction::DeleteData { slot, .. } => {
                self.expression(slot, span);
                self.value_type(
                    slot,
                    Some(crate::ValueType::Integer),
                    "E_DELDATA_SLOT_TYPE",
                    "DELDATA slot must be an integer",
                    span,
                );
            }
            Instruction::LoadData { slot, .. } => {
                self.expression(slot, span);
                self.value_type(
                    slot,
                    Some(crate::ValueType::Integer),
                    "E_LOADDATA_SLOT_TYPE",
                    "LOADDATA slot must be an integer",
                    span,
                );
            }
            Instruction::LoadGlobal { .. } => {}
            Instruction::SaveGlobal { .. } => {}
            Instruction::GetTime { .. } => {}
            Instruction::LoadChara { name, .. } => {
                self.expression(name, span);
                self.value_type(
                    name,
                    Some(ValueType::String),
                    "E_LOADCHARA_NAME_TYPE",
                    "LOADCHARA filename must be a string",
                    span,
                );
            }
            Instruction::SaveChara(value) => {
                let crate::SaveCharaInstruction {
                    name,
                    description,
                    characters,
                    ..
                } = value.as_ref();
                self.expression(name, span);
                self.expression(description, span);
                self.value_type(
                    name,
                    Some(ValueType::String),
                    "E_SAVECHARA_NAME_TYPE",
                    "SAVECHARA filename must be a string",
                    span,
                );
                self.value_type(
                    description,
                    Some(ValueType::String),
                    "E_SAVECHARA_DESCRIPTION_TYPE",
                    "SAVECHARA description must be a string",
                    span,
                );
                for character in characters {
                    self.expression(character, span);
                    self.value_type(
                        character,
                        Some(ValueType::Integer),
                        "E_SAVECHARA_SLOT_TYPE",
                        "SAVECHARA character slots must be integers",
                        span,
                    );
                }
            }
            Instruction::VariableSize { variable, .. } => {
                self.variable(*variable, span);
                if self
                    .program
                    .variable_layouts
                    .get(*variable as usize)
                    .is_none_or(|layout| layout.forbidden || layout.dimensions.is_empty())
                {
                    self.error(
                        "E_VARSIZE_ARRAY",
                        "VARSIZE command requires an array variable",
                        span,
                    );
                }
            }
            Instruction::BindReference { target, source, .. } => {
                self.variable(*target, span);
                let target_layout = self.program.variable_layouts.get(*target as usize);
                if target_layout.is_none_or(|layout| !layout.reference) {
                    self.error(
                        "E_REFERENCE_TARGET",
                        "reference destination must be declared with REF",
                        span,
                    );
                }
                match source.as_ref() {
                    crate::ReferenceSource::Variable(source) => {
                        self.variable(*source, span);
                    }
                    crate::ReferenceSource::Name(name) => {
                        self.expression(name, span);
                        self.value_type(
                            name,
                            Some(ValueType::String),
                            "E_REFERENCE_NAME_TYPE",
                            "REFBYNAME source must be a string",
                            span,
                        );
                    }
                }
            }
            Instruction::StringLength { value, .. } => {
                self.expression(value, span);
                self.value_type(
                    value,
                    Some(ValueType::String),
                    "E_STRLEN_TYPE",
                    "string length command requires a string",
                    span,
                );
            }
            Instruction::EncodeUnicode { value, .. } => {
                self.expression(value, span);
                self.value_type(
                    value,
                    Some(ValueType::String),
                    "E_ENCODETOUNI_TYPE",
                    "ENCODETOUNI command requires a string",
                    span,
                );
            }
            Instruction::Randomize { seed, .. } => {
                self.expression(seed, span);
                self.value_type(
                    seed,
                    Some(ValueType::Integer),
                    "E_RANDOMIZE_TYPE",
                    "RANDOMIZE seed must be an integer",
                    span,
                );
            }
            Instruction::DumpRandom { target, .. } | Instruction::InitRandom { target, .. } => {
                self.variable(*target, span);
                if self
                    .program
                    .variable_layouts
                    .get(*target as usize)
                    .is_none_or(|layout| {
                        layout.forbidden
                            || layout.constant
                            || layout.value_type != ValueType::Integer
                            || layout.dimensions.as_slice() != [625]
                    })
                {
                    self.error(
                        "E_RANDDATA_LAYOUT",
                        "RANDDATA must be a mutable integer array with 625 elements",
                        span,
                    );
                }
            }
            Instruction::BitUpdate(value) => {
                self.assignment_target(&value.target, span);
                self.expressions(&value.bits, span);
                if let Some(layout) = self
                    .program
                    .variable_layouts
                    .get(value.target.variable as usize)
                    && (layout.value_type != ValueType::Integer || layout.constant)
                {
                    self.error(
                        "E_BIT_TARGET",
                        "bit update target must be a mutable integer variable",
                        span,
                    );
                }
                for bit in &value.bits {
                    self.value_type(
                        bit,
                        Some(ValueType::Integer),
                        "E_BIT_TYPE",
                        "bit index must be an integer",
                        span,
                    );
                }
            }
            Instruction::Split(value) => {
                let crate::SplitInstruction {
                    value,
                    separator,
                    target,
                    count,
                    ..
                } = value.as_ref();
                self.expression(value, span);
                self.expression(separator, span);
                self.target(target, span);
                self.assignment_target(count, span);
                self.value_type(
                    value,
                    Some(ValueType::String),
                    "E_SPLIT_VALUE_TYPE",
                    "SPLIT value must be a string",
                    span,
                );
                self.value_type(
                    separator,
                    Some(ValueType::String),
                    "E_SPLIT_SEPARATOR_TYPE",
                    "SPLIT separator must be a string",
                    span,
                );
                if let Some(layout) = self.program.variable_layouts.get(target.variable as usize)
                    && (layout.value_type != ValueType::String
                        || layout.dimensions.is_empty()
                        || layout.dimensions.len() > 3
                        || layout.constant)
                {
                    self.error(
                        "E_SPLIT_TARGET",
                        "SPLIT destination must be a mutable string array",
                        span,
                    );
                }
                if let Some(layout) = self.program.variable_layouts.get(count.variable as usize)
                    && (layout.value_type != ValueType::Integer || layout.constant)
                {
                    self.error(
                        "E_SPLIT_COUNT",
                        "SPLIT count target must be a mutable integer variable",
                        span,
                    );
                }
            }
            Instruction::HtmlTagSplit(value) => {
                self.expression(&value.value, span);
                self.variable(value.output, span);
                self.assignment_target(&value.count, span);
                self.value_type(
                    &value.value,
                    Some(ValueType::String),
                    "E_HTML_TAGSPLIT_VALUE_TYPE",
                    "HTML_TAGSPLIT value must be a string",
                    span,
                );
                if let Some(layout) = self.program.variable_layouts.get(value.output as usize)
                    && (layout.value_type != ValueType::String
                        || layout.dimensions.len() != 1
                        || layout.character
                        || layout.constant)
                {
                    self.error(
                        "E_HTML_TAGSPLIT_OUTPUT",
                        "HTML_TAGSPLIT output must be a mutable non-character one-dimensional string array",
                        span,
                    );
                }
                if let Some(layout) = self
                    .program
                    .variable_layouts
                    .get(value.count.variable as usize)
                    && (layout.value_type != ValueType::Integer || layout.constant)
                {
                    self.error(
                        "E_HTML_TAGSPLIT_COUNT",
                        "HTML_TAGSPLIT count target must be a mutable integer variable",
                        span,
                    );
                }
            }
            Instruction::Swap(value) => {
                self.assignment_target(&value.left, span);
                self.assignment_target(&value.right, span);
                let left_layout = self
                    .program
                    .variable_layouts
                    .get(value.left.variable as usize);
                let right_layout = self
                    .program
                    .variable_layouts
                    .get(value.right.variable as usize);
                if left_layout.is_some_and(|layout| layout.constant)
                    || right_layout.is_some_and(|layout| layout.constant)
                {
                    self.error(
                        "E_SWAP_CONST",
                        "SWAP targets must be mutable variables",
                        span,
                    );
                }
                if let (Some(left), Some(right)) = (left_layout, right_layout)
                    && left.value_type != right.value_type
                {
                    self.error(
                        "E_SWAP_TYPE",
                        "SWAP targets must have the same value type",
                        span,
                    );
                }
            }
            Instruction::ArrayCopy(value) => {
                self.expression(&value.source, span);
                self.expression(&value.destination, span);
            }
            Instruction::ArrayRemove(value) => {
                let crate::ArrayRemoveInstruction {
                    target,
                    start,
                    count,
                    ..
                } = value.as_ref();
                self.target(target, span);
                self.expression(start, span);
                self.expression(count, span);
            }
            Instruction::ArraySort(value) => {
                let crate::ArraySortInstruction {
                    target,
                    start,
                    count,
                    ..
                } = value.as_ref();
                self.target(target, span);
                self.optional_expression(start, span);
                self.optional_expression(count, span);
            }
            Instruction::ArrayShift(value) => {
                let crate::ArrayShiftInstruction {
                    target,
                    shift,
                    fill,
                    start,
                    count,
                    ..
                } = value.as_ref();
                self.target(target, span);
                self.expression(shift, span);
                self.expression(fill, span);
                self.optional_expression(start, span);
                self.optional_expression(count, span);
            }
            Instruction::Jump { target, .. } => self.jump(*target, function, span),
            Instruction::DynamicGoto {
                name,
                missing_target,
                ..
            } => {
                self.expression(name, span);
                if let Some(target) = missing_target {
                    self.jump(*target, function, span);
                }
            }
            Instruction::JumpIfFalse {
                condition, target, ..
            } => {
                self.expression(condition, span);
                self.value_type(
                    condition,
                    Some(ValueType::Integer),
                    "E_VERIFY_CONDITION_TYPE",
                    "condition must be an integer",
                    span,
                );
                self.jump(*target, function, span);
            }
            Instruction::JumpIfLoopEnd(value) => {
                let crate::JumpIfLoopEndInstruction {
                    variable,
                    end,
                    step,
                    target,
                    ..
                } = value.as_ref();
                self.assignment_target(variable, span);
                self.assignment_target(end, span);
                self.assignment_target(step, span);
                self.jump(*target, function, span);
            }
            Instruction::Call {
                function: target,
                arguments,
                ..
            } => {
                self.function(*target, span);
                if !self.program.project_config.runtime_flag("CompatiCallEvent")
                    && self
                        .program
                        .function(*target)
                        .is_some_and(|target| target.event)
                {
                    self.error(
                        "E_VERIFY_CALL_EVENT",
                        "CALL cannot target an event function",
                        span,
                    );
                }
                for (index, argument) in arguments.iter().enumerate() {
                    let is_reference = self
                        .program
                        .functions
                        .get(*target as usize)
                        .and_then(|function| function.parameters.get(index))
                        .and_then(|parameter| {
                            self.program
                                .variable_layouts
                                .get(parameter.target.variable as usize)
                        })
                        .is_some_and(|layout| layout.reference);
                    if is_reference {
                        if let Some(variable) =
                            argument.as_ref().and_then(reference_argument_variable)
                        {
                            self.variable(variable, span);
                        } else if let Some(argument) = argument {
                            self.expression(argument, span);
                        }
                    } else if let Some(argument) = argument {
                        self.expression(argument, span);
                    }
                }
                self.function_arguments(*target, arguments, span);
            }
            Instruction::DynamicCall(value) => {
                self.expression(&value.name, span);
                self.optional_expressions(&value.arguments, span);
                if let Some(target) = value.missing_target {
                    self.jump(target, function, span);
                }
            }
            Instruction::Begin {
                function: target, ..
            } => self.function(*target, span),
            Instruction::DefaultTitle { .. } => {}
            Instruction::CallEvent {
                function: target, ..
            } => {
                self.function(*target, span);
                if self
                    .program
                    .function(*target)
                    .is_some_and(|target| !target.event)
                {
                    self.error(
                        "E_VERIFY_EVENT_TARGET",
                        "event dispatch requires an event function",
                        span,
                    );
                }
            }
            Instruction::Return {
                values,
                function_value,
                ..
            } => {
                self.expressions(values, span);
                let expected = function.return_type;
                if expected.is_some() != *function_value {
                    self.error(
                        "E_VERIFY_RETURN_KIND",
                        format!(
                            "{} uses the wrong return instruction for its function kind",
                            function.name
                        ),
                        span,
                    );
                }
                if let (Some(value), Some(expected)) = (values.first(), expected) {
                    self.value_type(
                        value,
                        Some(expected),
                        "E_VERIFY_RETURN_TYPE",
                        "function return does not match its declared type",
                        span,
                    );
                }
            }
            Instruction::ReturnForm { value, .. } => {
                self.expression(value, span);
                self.value_type(
                    value,
                    Some(ValueType::String),
                    "E_VERIFY_RETURNFORM_TYPE",
                    "RETURNFORM must produce a string before dynamic evaluation",
                    span,
                );
            }
            Instruction::Input {
                arguments: values, ..
            }
            | Instruction::TimedInput {
                arguments: values, ..
            }
            | Instruction::SetColor {
                components: values, ..
            }
            | Instruction::AddCharacters { values, .. }
            | Instruction::CharacterOperation { values, .. } => self.expressions(values, span),
            Instruction::Graphics(value) => {
                self.expressions(&value.arguments, span);
                if let Some(matrix) = &value.matrix {
                    let (expected, error, name) = match value.command {
                        crate::GraphicsCommand::DrawGraphics => {
                            (10, "E_GDRAWG_COLOR_MATRIX", "GDRAWG")
                        }
                        crate::GraphicsCommand::DrawSprite => {
                            (6, "E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE")
                        }
                        _ => (
                            usize::MAX,
                            "E_VERIFY_GRAPHICS_MATRIX",
                            "graphics instruction",
                        ),
                    };
                    self.color_matrix(matrix, error, name, span);
                    if value.arguments.len() != expected {
                        self.error(
                            "E_VERIFY_GRAPHICS_MATRIX",
                            "only GDRAWG or GDRAWSPRITE may carry a color matrix",
                            span,
                        );
                    }
                }
            }
            Instruction::BackgroundImage {
                command, arguments, ..
            } => {
                self.expressions(arguments, span);
                let valid = match command {
                    crate::BackgroundImageCommand::Set => (1..=3).contains(&arguments.len()),
                    crate::BackgroundImageCommand::Remove => arguments.len() == 1,
                    crate::BackgroundImageCommand::Clear => arguments.is_empty(),
                };
                if !valid {
                    self.error(
                        "E_VERIFY_BACKGROUND_ARGS",
                        "background image instruction has an invalid argument count",
                        span,
                    );
                }
                for argument in arguments {
                    self.value_type(
                        argument,
                        Some(ValueType::String),
                        "E_VERIFY_BACKGROUND_TYPE",
                        "background image form arguments must produce strings",
                        span,
                    );
                }
            }
            Instruction::PrimitiveInput { timeout, .. } => self.expression(timeout, span),
            Instruction::PickupCharacters(value) => {
                self.expressions(&value.values, span);
                if value.values.len() != value.allow_negative.len() {
                    self.error(
                        "E_VERIFY_PICKUPCHARA",
                        "PICKUPCHARA value and flag counts differ",
                        span,
                    );
                }
            }
            Instruction::SortCharacters { key, .. } => {
                self.variable(key.variable, span);
                self.expressions(&key.indices, span);
                let valid = self
                    .program
                    .variable_layouts
                    .get(key.variable as usize)
                    .is_some_and(|layout| {
                        layout.character
                            && !layout.forbidden
                            && layout.computed == crate::ComputedVariable::None
                            && matches!(
                                key.indices.len().checked_sub(layout.dimensions.len()),
                                Some(0 | 1)
                            )
                    });
                if !valid {
                    self.error(
                        "E_SORTCHARA_KEY",
                        "SORTCHARA key must fully index a character variable",
                        span,
                    );
                }
            }
            Instruction::ParameterUpdate { character, .. } => {
                self.optional_expression(character, span);
                if let Some(character) = character {
                    self.value_type(
                        character,
                        Some(ValueType::Integer),
                        "E_CUPCHECK_TYPE",
                        "CUPCHECK character index must be an integer",
                        span,
                    );
                }
            }
            Instruction::TimedWait(value) => {
                self.expression(&value.timeout, span);
                self.expression(&value.force, span);
            }
            Instruction::ClearLine { lines, .. } => self.expression(lines, span),
            Instruction::Redraw { mode, .. } => self.expression(mode, span),
            Instruction::Audio(value) => {
                self.optional_expression(&value.path, span);
                self.optional_expression(&value.value, span);
            }
            Instruction::Fault(value) => {
                let checks = &value.checks;
                for (value, expected) in checks {
                    self.expression(value, span);
                    self.value_type(
                        value,
                        Some(*expected),
                        "E_FAULT_ARGUMENT_TYPE",
                        "canonical fault argument has the wrong type",
                        span,
                    );
                }
            }
            Instruction::DebugClear { .. }
            | Instruction::UpdateCheck { .. }
            | Instruction::SaveGame { .. }
            | Instruction::StopCallTrain { .. } => {}
            Instruction::TrackBuiltin { .. } => unreachable!(),
            Instruction::CallTrain { count, span } => self.expression(count, *span),
            Instruction::DoTrain { command, span } => self.expression(command, *span),
        }
    }

    fn expression(&mut self, code: &ExprCode, span: Span) {
        if self.expression_depth == 0 {
            self.expression_too_deep = false;
            self.expression_types.get_mut().clear();
        } else if self.expression_too_deep {
            return;
        }
        if self.expression_depth >= MAX_EXPRESSION_DEPTH {
            self.expression_too_deep = true;
            self.error("E_EXPR_DEPTH", "expression exceeds the nesting limit", span);
            return;
        }
        self.expression_depth += 1;
        self.expression_inner(code, span);
        self.expression_depth -= 1;
    }

    fn expression_inner(&mut self, code: &ExprCode, span: Span) {
        let mut depth = 0_i32;
        for op in code {
            match op {
                ExprOp::String(id) | ExprOp::LiteralString(id) => {
                    if !self.allow_runtime_ids && *id as usize >= self.program.strings.len() {
                        self.error(
                            "E_VERIFY_STRING_ID",
                            format!("invalid string id {id}"),
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::Utf16String(id) => {
                    if self.allow_runtime_ids && *id as usize >= self.program.strings.len() {
                        depth += 1;
                        continue;
                    }
                    let valid = *self.utf16_strings.entry(*id).or_insert_with(|| {
                        self.program
                            .strings
                            .get(*id as usize)
                            .and_then(|value| crate::expr::utf16_string_units(value))
                            .is_some()
                    });
                    if !valid {
                        self.error(
                            "E_VERIFY_STRING_ID",
                            format!("invalid UTF-16 string id {id}"),
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::Load(variable) => {
                    self.variable(*variable, span);
                    self.require_full_array_index(*variable, 0, span);
                    depth += 1;
                }
                ExprOp::LoadIndexed(expression) => {
                    self.variable(expression.variable, span);
                    self.expressions(&expression.indices, span);
                    self.rank(expression.variable, expression.indices.len(), span);
                    self.require_full_array_index(
                        expression.variable,
                        expression.indices.len(),
                        span,
                    );
                    depth += 1;
                }
                ExprOp::Mutate(expression) => {
                    self.assignment_target(&expression.target, span);
                    if self
                        .program
                        .variable_layouts
                        .get(expression.target.variable as usize)
                        .is_some_and(|layout| layout.value_type != ValueType::Integer)
                    {
                        self.error(
                            "E_VERIFY_MUTATION_TYPE",
                            "increment and decrement require an integer variable",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::Builtin(expression) => {
                    let spec = BUILTINS.get(expression.builtin as usize);
                    if spec.is_none() {
                        self.error(
                            "E_VERIFY_BUILTIN_ID",
                            format!("invalid builtin id {}", expression.builtin),
                            span,
                        );
                    }
                    self.expressions(&expression.arguments, span);
                    if let Some(spec) = spec {
                        self.builtin_implementation(spec, span);
                        self.builtin_arguments(spec.name, spec.forms, &expression.arguments, span);
                    }
                    depth += 1;
                }
                ExprOp::BuiltinColorMatrix(expression) => {
                    let spec = BUILTINS.get(expression.builtin as usize);
                    if spec.is_none() {
                        self.error(
                            "E_VERIFY_BUILTIN_ID",
                            format!("invalid builtin id {}", expression.builtin),
                            span,
                        );
                    }
                    self.expressions(&expression.arguments, span);
                    if let Some(spec) = spec {
                        self.builtin_implementation(spec, span);
                        if !matches!(spec.name, "GDRAWG" | "GDRAWSPRITE") {
                            self.error(
                                "E_VERIFY_GRAPHICS_MATRIX",
                                "only GDRAWG or GDRAWSPRITE may carry a color matrix",
                                span,
                            );
                        }
                        self.builtin_arguments(spec.name, spec.forms, &expression.arguments, span);
                    }
                    let (error, name) = if spec.is_some_and(|spec| spec.name == "GDRAWSPRITE") {
                        ("E_GDRAWSPRITE_COLOR_MATRIX", "GDRAWSPRITE")
                    } else {
                        ("E_GDRAWG_COLOR_MATRIX", "GDRAWG")
                    };
                    self.color_matrix(&expression.matrix, error, name, span);
                    depth += 1;
                }
                ExprOp::GetNum(expression) => {
                    self.variable(expression.variable, span);
                    self.expression(&expression.key, span);
                    self.optional_expression(&expression.dimension, span);
                    depth += 1;
                }
                ExprOp::ArrayMultiSort(arrays) => {
                    if arrays.is_empty() {
                        self.error(
                            "E_ARRAYMSORT_ARGS",
                            "ARRAYMSORT requires at least one array",
                            span,
                        );
                    }
                    for (index, variable) in arrays.iter().enumerate() {
                        self.variable(*variable, span);
                        let Some(layout) = self.program.variable_layouts.get(*variable as usize)
                        else {
                            continue;
                        };
                        let rank_valid = if index == 0 {
                            layout.dimensions.len() == 1
                        } else {
                            (1..=3).contains(&layout.dimensions.len())
                        };
                        if layout.character
                            || layout.constant
                            || layout.computed != crate::ComputedVariable::None
                            || !rank_valid
                        {
                            self.error(
                                "E_ARRAYMSORT_VARIABLE",
                                "ARRAYMSORT requires mutable non-character arrays and a one-dimensional key",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::ArrayMultiSortEx(expression) => {
                    let ArrayMultiSortExExpr {
                        key,
                        key_variable,
                        arrays,
                        ascending,
                        fixed_length,
                    } = expression.as_ref();
                    self.expression(key, span);
                    self.variable(*arrays, span);
                    if let Some(value) = ascending {
                        self.expression(value, span);
                        self.value_type(
                            value,
                            Some(ValueType::Integer),
                            "E_ARRAYMSORTEX_TYPE",
                            "ARRAYMSORTEX ascending flag must be an integer",
                            span,
                        );
                    }
                    if let Some(value) = fixed_length {
                        self.expression(value, span);
                        self.value_type(
                            value,
                            Some(ValueType::Integer),
                            "E_ARRAYMSORTEX_TYPE",
                            "ARRAYMSORTEX fixed length must be an integer",
                            span,
                        );
                    }
                    if let Some(variable) = key_variable {
                        self.variable(*variable, span);
                        if self
                            .program
                            .variable_layouts
                            .get(*variable as usize)
                            .is_some_and(|layout| {
                                layout.dimensions.len() != 1
                                    || layout.character
                                    || layout.constant
                                    || layout.computed != crate::ComputedVariable::None
                            })
                        {
                            self.error("E_ARRAYMSORTEX_TYPE", "ARRAYMSORTEX key must be a mutable non-character one-dimensional array", span);
                        }
                    } else {
                        self.value_type(
                            key,
                            Some(ValueType::String),
                            "E_ARRAYMSORTEX_TYPE",
                            "ARRAYMSORTEX key must be an array or a string variable name",
                            span,
                        );
                    }
                    if let Some(layout) = self.program.variable_layouts.get(*arrays as usize)
                        && (layout.value_type != ValueType::String
                            || layout.dimensions.len() != 1
                            || layout.character
                            || layout.constant)
                    {
                        self.error(
                            "E_ARRAYMSORTEX_NAMES",
                            "ARRAYMSORTEX array-name list must be a mutable non-character string array",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::ArrayAggregate(expression) => {
                    let crate::ArrayAggregateExpr {
                        target,
                        start,
                        end,
                        across_characters,
                        ..
                    } = expression.as_ref();
                    self.target(target, span);
                    self.optional_expression(start, span);
                    self.optional_expression(end, span);
                    let Some(layout) = self.program.variable_layouts.get(target.variable as usize)
                    else {
                        depth += 1;
                        continue;
                    };
                    let valid = layout.value_type == ValueType::Integer
                        && !layout.dimensions.is_empty()
                        && if *across_characters {
                            layout.character && character_array_reference_rank(layout, target)
                        } else {
                            array_row_reference_rank(layout, target)
                        };
                    if !valid {
                        self.error(
                            "E_ARRAY_AGGREGATE_TYPE",
                            "array aggregate requires an integer array reduced to one dimension",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::StringJoin(expression) => {
                    let crate::StringJoinExpr {
                        target,
                        delimiter,
                        start,
                        count,
                    } = expression.as_ref();
                    self.target(target, span);
                    self.optional_expression(delimiter, span);
                    self.optional_expression(start, span);
                    self.optional_expression(count, span);
                    let valid_target = self
                        .program
                        .variable_layouts
                        .get(target.variable as usize)
                        .map_or(self.allow_runtime_ids, |layout| {
                            matches!(layout.value_type, ValueType::Integer | ValueType::String)
                                && !layout.dimensions.is_empty()
                                && array_row_reference_rank(layout, target)
                        });
                    if !valid_target {
                        self.error(
                            "E_STRJOIN_TARGET",
                            "STRJOIN requires an integer or string array reduced to one dimension",
                            span,
                        );
                    }
                    if let Some(delimiter) = delimiter {
                        self.value_type(
                            delimiter,
                            Some(ValueType::String),
                            "E_STRJOIN_TYPE",
                            "STRJOIN delimiter must be a string",
                            span,
                        );
                    }
                    for argument in [start, count].into_iter().flatten() {
                        self.value_type(
                            argument,
                            Some(ValueType::Integer),
                            "E_STRJOIN_TYPE",
                            "STRJOIN range arguments must be integers",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::MapGetKeys(expression) => {
                    let MapGetKeysExpr {
                        name,
                        output,
                        do_output,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.optional_expression(do_output, span);
                    self.value_type(
                        name,
                        Some(ValueType::String),
                        "E_MAP_GETKEYS_TYPE",
                        "MAP_GETKEYS map name must be a string",
                        span,
                    );
                    if let Some(do_output) = do_output {
                        self.value_type(
                            do_output,
                            Some(ValueType::Integer),
                            "E_MAP_GETKEYS_TYPE",
                            "MAP_GETKEYS output flag must be an integer",
                            span,
                        );
                    }
                    if let Some(output) = output {
                        self.target(output, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(output.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::String
                                    && layout.dimensions.len() == 1
                                    && !layout.character
                                    && !layout.constant
                                    && !layout.reference
                            });
                        if !valid {
                            self.error(
                                "E_MAP_GETKEYS_TARGET",
                                "MAP_GETKEYS output must be a mutable one-dimensional string array",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::DataTableSelect(expression) => {
                    let crate::DataTableSelectExpr {
                        name,
                        filter,
                        sort,
                        output,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.optional_expression(filter, span);
                    self.optional_expression(sort, span);
                    for expression in [Some(name), filter.as_ref(), sort.as_ref()]
                        .into_iter()
                        .flatten()
                    {
                        self.value_type(
                            expression,
                            Some(ValueType::String),
                            "E_DT_SELECT_TYPE",
                            "DT_SELECT table, filter, and sort arguments must be strings",
                            span,
                        );
                    }
                    if let Some(output) = output {
                        self.target(output, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(output.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::Integer
                                    && layout.dimensions.len() == 1
                                    && !layout.character
                                    && !layout.constant
                            });
                        if !valid {
                            self.error(
                                "E_DT_SELECT_TARGET",
                                "DT_SELECT output must be a mutable one-dimensional integer array",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::DataTableColumnNames(expression) => {
                    self.expression(&expression.name, span);
                    self.value_type(
                        &expression.name,
                        Some(ValueType::String),
                        "E_DT_COLUMN_NAMES_TYPE",
                        "DT_COLUMN_NAMES table name must be a string",
                        span,
                    );
                    if let Some(output) = expression.output {
                        let valid = self.program.variable_layouts.get(output as usize).map_or(
                            self.allow_runtime_ids,
                            |layout| {
                                layout.value_type == ValueType::String
                                    && layout.dimensions.len() == 1
                                    && !layout.character
                                    && !layout.constant
                            },
                        );
                        if !valid {
                            self.error(
                                "E_DT_COLUMN_NAMES_TARGET",
                                "DT_COLUMN_NAMES output must be a mutable one-dimensional string array",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::DataTableRowWrite(expression) => {
                    let DataTableRowWriteExpr {
                        set,
                        name,
                        id,
                        columns,
                        values,
                        count,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.optional_expression(id, span);
                    self.expression(count, span);
                    self.value_type(
                        name,
                        Some(ValueType::String),
                        "E_BUILTIN_TYPE",
                        "DataTable row table name must be a string",
                        span,
                    );
                    self.value_type(
                        count,
                        Some(ValueType::Integer),
                        "E_BUILTIN_TYPE",
                        "DataTable row array count must be an integer",
                        span,
                    );
                    if *set {
                        if let Some(id) = id {
                            self.value_type(
                                id,
                                Some(ValueType::Integer),
                                "E_BUILTIN_TYPE",
                                "DT_ROW_SET row id must be an integer",
                                span,
                            );
                        } else {
                            self.error("E_DT_ROW_WRITE_ARGS", "DT_ROW_SET requires a row id", span);
                        }
                    }
                    let valid_columns = self
                        .program
                        .variable_layouts
                        .get(*columns as usize)
                        .map_or(self.allow_runtime_ids, |layout| {
                            layout.value_type == ValueType::String
                                && layout.dimensions.len() == 1
                                && !layout.character
                                && !layout.constant
                        });
                    let valid_values = self.program.variable_layouts.get(*values as usize).map_or(
                        self.allow_runtime_ids,
                        |layout| {
                            matches!(layout.value_type, ValueType::Integer | ValueType::String)
                                && layout.dimensions.len() == 1
                                && !layout.character
                                && !layout.constant
                        },
                    );
                    if !valid_columns || !valid_values {
                        self.error(
                            "E_DT_ROW_WRITE_TARGET",
                            "DataTable row array overload requires a string column array and a one-dimensional integer or string value array",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::DataTableRowPairs(expression) => {
                    let DataTableRowPairsExpr {
                        set,
                        name,
                        id,
                        pairs,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.optional_expression(id, span);
                    self.value_type(
                        name,
                        Some(ValueType::String),
                        "E_BUILTIN_TYPE",
                        "DataTable row table name must be a string",
                        span,
                    );
                    if *set {
                        if let Some(id) = id {
                            self.value_type(
                                id,
                                Some(ValueType::Integer),
                                "E_BUILTIN_TYPE",
                                "DT_ROW_SET row id must be an integer",
                                span,
                            );
                        } else {
                            self.error("E_DT_ROW_WRITE_ARGS", "DT_ROW_SET requires a row id", span);
                        }
                    }
                    for (column, value) in pairs {
                        self.expression(column, span);
                        self.optional_expression(value, span);
                        self.value_type(
                            column,
                            Some(ValueType::String),
                            "E_BUILTIN_TYPE",
                            "DataTable row column names must be strings",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::DataTableRowRemove(expression) => {
                    self.expression(&expression.name, span);
                    self.expression(&expression.count, span);
                    self.value_type(
                        &expression.name,
                        Some(ValueType::String),
                        "E_BUILTIN_TYPE",
                        "DT_ROW_REMOVE table name must be a string",
                        span,
                    );
                    self.value_type(
                        &expression.count,
                        Some(ValueType::Integer),
                        "E_BUILTIN_TYPE",
                        "DT_ROW_REMOVE count must be an integer",
                        span,
                    );
                    let valid = self
                        .program
                        .variable_layouts
                        .get(expression.ids as usize)
                        .map_or(self.allow_runtime_ids, |layout| {
                            layout.value_type == ValueType::Integer
                                && layout.dimensions.len() == 1
                                && !layout.character
                                && !layout.constant
                        });
                    if !valid {
                        self.error(
                            "E_DT_ROW_REMOVE_TARGET",
                            "DT_ROW_REMOVE ids must be a mutable one-dimensional integer array",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::DataTableToXml(expression) => {
                    self.expression(&expression.name, span);
                    self.value_type(
                        &expression.name,
                        Some(ValueType::String),
                        "E_DT_XML_TYPE",
                        "DT_TOXML table name must be a string",
                        span,
                    );
                    if let Some(output) = &expression.schema_output {
                        for index in &output.indices {
                            self.expression(index, span);
                        }
                        let valid = self
                            .program
                            .variable_layouts
                            .get(output.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::String
                                    && layout.dimensions.len() == 1
                                    && !layout.character
                                    && !layout.constant
                            });
                        if !valid {
                            self.error(
                                "E_DT_XML_TARGET",
                                "DT_TOXML schema output must be a mutable one-dimensional string array",
                                span,
                            );
                        }
                        if output.indices.len() > 1 {
                            self.error(
                                "E_DT_XML_TARGET",
                                "DT_TOXML schema output must be a scalar or one-dimensional string array target",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::XmlGet(value) => {
                    let crate::XmlGetExpr {
                        by_name,
                        source,
                        path,
                        output_argument,
                        output_variable,
                        output_style,
                    } = value.as_ref();
                    self.expression(source, span);
                    self.expression(path, span);
                    if *by_name {
                        self.value_type(
                            source,
                            Some(ValueType::String),
                            "E_XML_GET_TYPE",
                            "XML_GET_BYNAME document name must be a string",
                            span,
                        );
                    }
                    self.value_type(
                        path,
                        Some(ValueType::String),
                        "E_XML_GET_TYPE",
                        "XML_GET XPath must be a string",
                        span,
                    );
                    let reference_output = output_variable.and_then(|variable| {
                        self.variable(variable, span);
                        self.program.variable_layouts.get(variable as usize)
                    });
                    if let Some(layout) = reference_output {
                        if layout.value_type == ValueType::String {
                            if layout.dimensions.len() != 1
                                || layout.character
                                || layout.constant
                                || layout.computed != crate::ComputedVariable::None
                            {
                                self.error(
                                    "E_XML_OUTPUT",
                                    "XML_GET output must be a mutable one-dimensional string array",
                                    span,
                                );
                            }
                        } else if let Some(output) = output_argument {
                            self.expression(output, span);
                            self.value_type(
                                output,
                                Some(ValueType::Integer),
                                "E_XML_GET_TYPE",
                                "XML_GET output flag must be an integer",
                                span,
                            );
                        }
                    } else if let Some(output) = output_argument {
                        self.expression(output, span);
                        self.value_type(
                            output,
                            Some(ValueType::Integer),
                            "E_XML_GET_TYPE",
                            "XML_GET output flag must be an integer",
                            span,
                        );
                    }
                    self.optional_expression(output_style, span);
                    if let Some(style) = output_style {
                        self.value_type(
                            style,
                            Some(ValueType::Integer),
                            "E_XML_GET_TYPE",
                            "XML_GET output style must be an integer",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::XmlSet(value) => {
                    let crate::XmlSetExpr {
                        by_name,
                        source,
                        source_target,
                        path,
                        value,
                        set_all,
                        style,
                    } = value.as_ref();
                    self.expression(source, span);
                    self.expression(path, span);
                    self.expression(value, span);
                    self.value_type(
                        path,
                        Some(ValueType::String),
                        "E_XML_SET_TYPE",
                        "XML_SET XPath must be a string",
                        span,
                    );
                    self.value_type(
                        value,
                        Some(ValueType::String),
                        "E_XML_SET_TYPE",
                        "XML_SET value must be a string",
                        span,
                    );
                    if *by_name {
                        self.value_type(
                            source,
                            Some(ValueType::String),
                            "E_XML_SET_TYPE",
                            "XML_SET_BYNAME document name must be a string",
                            span,
                        );
                    } else if let Some(target) = source_target {
                        self.xml_mutation_target(target, "E_XML_SET_SOURCE", "XML_SET", span);
                    }
                    self.optional_expression(set_all, span);
                    if let Some(set_all) = set_all {
                        self.value_type(
                            set_all,
                            Some(ValueType::Integer),
                            "E_XML_SET_TYPE",
                            "XML_SET setAll must be an integer",
                            span,
                        );
                    }
                    self.optional_expression(style, span);
                    if let Some(style) = style {
                        self.value_type(
                            style,
                            Some(ValueType::Integer),
                            "E_XML_SET_TYPE",
                            "XML_SET output type must be an integer",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::XmlRemove(value) => {
                    let crate::XmlRemoveExpr {
                        by_name,
                        source,
                        source_target,
                        path,
                        set_all,
                        ..
                    } = value.as_ref();
                    self.expression(source, span);
                    self.expression(path, span);
                    self.value_type(
                        path,
                        Some(ValueType::String),
                        "E_XML_REMOVE_TYPE",
                        "XML_REMOVE XPath must be a string",
                        span,
                    );
                    if *by_name {
                        self.value_type(
                            source,
                            Some(ValueType::String),
                            "E_XML_REMOVE_TYPE",
                            "XML_REMOVE_BYNAME document name must be a string",
                            span,
                        );
                    } else if let Some(target) = source_target {
                        self.xml_mutation_target(target, "E_XML_REMOVE_SOURCE", "XML_REMOVE", span);
                    }
                    self.optional_expression(set_all, span);
                    if let Some(set_all) = set_all {
                        self.value_type(
                            set_all,
                            Some(ValueType::Integer),
                            "E_XML_REMOVE_TYPE",
                            "XML_REMOVE setAll must be an integer",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::XmlAdd(value) => {
                    let crate::XmlAddExpr {
                        by_name,
                        source,
                        source_target,
                        path,
                        payload,
                        attribute_value,
                        method,
                        set_all,
                        ..
                    } = value.as_ref();
                    self.expression(source, span);
                    self.expression(path, span);
                    self.expression(payload, span);
                    for (expression, message) in [
                        (path, "XML_ADD XPath must be a string"),
                        (payload, "XML_ADD payload must be a string"),
                    ] {
                        self.value_type(
                            expression,
                            Some(ValueType::String),
                            "E_XML_ADD_TYPE",
                            message,
                            span,
                        );
                    }
                    if *by_name {
                        self.value_type(
                            source,
                            Some(ValueType::String),
                            "E_XML_ADD_TYPE",
                            "XML_ADD_BYNAME document name must be a string",
                            span,
                        );
                    } else if let Some(target) = source_target {
                        self.xml_mutation_target(target, "E_XML_ADD_SOURCE", "XML_ADD", span);
                    }
                    self.optional_expression(attribute_value, span);
                    if let Some(value) = attribute_value {
                        self.value_type(
                            value,
                            Some(ValueType::String),
                            "E_XML_ADD_TYPE",
                            "XML_ADDATTRIBUTE value must be a string",
                            span,
                        );
                    }
                    for (expression, message) in [
                        (method, "XML_ADD method must be an integer"),
                        (set_all, "XML_ADD setAll must be an integer"),
                    ] {
                        self.optional_expression(expression, span);
                        if let Some(expression) = expression {
                            self.value_type(
                                expression,
                                Some(ValueType::Integer),
                                "E_XML_ADD_TYPE",
                                message,
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::XmlReplace(value) => {
                    let crate::XmlReplaceExpr {
                        by_name,
                        whole_document,
                        source,
                        source_target,
                        path,
                        replacement,
                        set_all,
                    } = value.as_ref();
                    self.expression(source, span);
                    self.expression(replacement, span);
                    self.value_type(
                        replacement,
                        Some(ValueType::String),
                        "E_XML_REPLACE_TYPE",
                        "XML_REPLACE replacement must be a string",
                        span,
                    );
                    self.optional_expression(path, span);
                    if let Some(path) = path {
                        self.value_type(
                            path,
                            Some(ValueType::String),
                            "E_XML_REPLACE_TYPE",
                            "XML_REPLACE XPath must be a string",
                            span,
                        );
                    }
                    if *by_name {
                        self.value_type(
                            source,
                            Some(ValueType::String),
                            "E_XML_REPLACE_TYPE",
                            "XML_REPLACE_BYNAME document name must be a string",
                            span,
                        );
                    } else if !*whole_document && let Some(target) = source_target {
                        self.xml_mutation_target(
                            target,
                            "E_XML_REPLACE_SOURCE",
                            "XML_REPLACE",
                            span,
                        );
                    }
                    self.optional_expression(set_all, span);
                    if let Some(set_all) = set_all {
                        self.value_type(
                            set_all,
                            Some(ValueType::Integer),
                            "E_XML_REPLACE_TYPE",
                            "XML_REPLACE setAll must be an integer",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::Replace(expression) => {
                    let crate::ReplaceExpr {
                        source,
                        pattern,
                        replacement,
                        replacement_variable,
                        mode,
                    } = expression.as_ref();
                    for (expression, message) in [
                        (source, "REPLACE source must be a string"),
                        (pattern, "REPLACE pattern must be a string"),
                    ] {
                        self.expression(expression, span);
                        self.value_type(
                            expression,
                            Some(ValueType::String),
                            "E_BUILTIN_TYPE",
                            message,
                            span,
                        );
                    }
                    self.expression(replacement, span);
                    self.optional_expression(mode, span);
                    if let Some(mode) = mode {
                        self.value_type(
                            mode,
                            Some(ValueType::Integer),
                            "E_BUILTIN_TYPE",
                            "REPLACE mode must be an integer",
                            span,
                        );
                    }
                    if let Some(variable) = replacement_variable {
                        self.variable(*variable, span);
                    }
                    self.value_type(
                        replacement,
                        Some(ValueType::String),
                        "E_BUILTIN_TYPE",
                        "REPLACE replacement must be a string or string array variable",
                        span,
                    );
                    depth += 1;
                }
                ExprOp::RegexMatch(expression) => {
                    let crate::RegexMatchExpr {
                        source,
                        pattern,
                        output,
                        group_count,
                        matches,
                    } = expression.as_ref();
                    self.expression(source, span);
                    self.expression(pattern, span);
                    self.optional_expression(output, span);
                    self.value_type(
                        source,
                        Some(ValueType::String),
                        "E_REGEXPMATCH_TYPE",
                        "REGEXPMATCH source must be a string",
                        span,
                    );
                    self.value_type(
                        pattern,
                        Some(ValueType::String),
                        "E_REGEXPMATCH_TYPE",
                        "REGEXPMATCH pattern must be a string",
                        span,
                    );
                    if let Some(output) = output {
                        self.value_type(
                            output,
                            Some(ValueType::Integer),
                            "E_REGEXPMATCH_TYPE",
                            "REGEXPMATCH output flag must be an integer",
                            span,
                        );
                    }
                    if let Some(group_count) = group_count {
                        self.target(group_count, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(group_count.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::Integer && !layout.constant
                            });
                        if !valid {
                            self.error(
                                "E_REGEXPMATCH_GROUP_COUNT",
                                "REGEXPMATCH group count must be a mutable integer variable",
                                span,
                            );
                        }
                    }
                    if let Some(matches) = matches {
                        self.target(matches, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(matches.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::String
                                    && layout.dimensions.len() == 1
                                    && !layout.character
                                    && !layout.constant
                                    && matches.indices.is_empty()
                            });
                        if !valid {
                            self.error(
                                "E_REGEXPMATCH_OUTPUT",
                                "REGEXPMATCH matches output must be a mutable one-dimensional string array",
                                span,
                            );
                        }
                    }
                    if group_count.is_some() != matches.is_some() {
                        self.error(
                            "E_REGEXPMATCH_ARGS",
                            "REGEXPMATCH reference outputs must be provided together",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::ArrayCount(expression) => {
                    let crate::ArrayCountExpr {
                        predicate,
                        target,
                        value,
                        upper,
                        start,
                        end,
                        across_characters,
                    } = expression.as_ref();
                    self.target(target, span);
                    self.expression(value, span);
                    self.optional_expression(upper, span);
                    self.optional_expression(start, span);
                    self.optional_expression(end, span);
                    let Some(layout) = self.program.variable_layouts.get(target.variable as usize)
                    else {
                        depth += 1;
                        continue;
                    };
                    let rank_valid = if *across_characters {
                        layout.character && character_array_reference_rank(layout, target)
                    } else {
                        layout.dimensions.len() == 1
                            && if layout.character {
                                target.indices.len() <= 2
                            } else {
                                target.indices.len() <= 1
                            }
                    };
                    let type_valid = match predicate {
                        crate::ArrayPredicate::Match => self
                            .expression_type(value)
                            .is_none_or(|value_type| value_type == layout.value_type),
                        crate::ArrayPredicate::InRange => {
                            layout.value_type == ValueType::Integer
                                && self
                                    .expression_type(value)
                                    .is_none_or(|value_type| value_type == ValueType::Integer)
                                && upper.as_ref().is_some_and(|upper| {
                                    self.expression_type(upper)
                                        .is_none_or(|value_type| value_type == ValueType::Integer)
                                })
                        }
                    };
                    if (!*across_characters && layout.dimensions.is_empty())
                        || !rank_valid
                        || !type_valid
                    {
                        self.error(
                            "E_ARRAY_COUNT_TYPE",
                            "array count target and comparison arguments have incompatible types or rank",
                            span,
                        );
                    }
                    for range in [start, end].into_iter().flatten() {
                        self.value_type(
                            range,
                            Some(ValueType::Integer),
                            "E_ARRAY_COUNT_TYPE",
                            "array count range arguments must be integers",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::CharacterFind(expression) => {
                    let crate::CharacterFindExpr {
                        target,
                        value,
                        start,
                        end,
                        ..
                    } = expression.as_ref();
                    self.target(target, span);
                    self.expression(value, span);
                    self.optional_expression(start, span);
                    self.optional_expression(end, span);
                    let Some(layout) = self.program.variable_layouts.get(target.variable as usize)
                    else {
                        depth += 1;
                        continue;
                    };
                    let valid = layout.character
                        && character_array_reference_rank(layout, target)
                        && self
                            .expression_type(value)
                            .is_none_or(|value_type| value_type == layout.value_type);
                    if !valid {
                        self.error(
                            "E_CHARACTER_FIND_TYPE",
                            "character search target and comparison value are incompatible",
                            span,
                        );
                    }
                    for range in [start, end].into_iter().flatten() {
                        self.value_type(
                            range,
                            Some(ValueType::Integer),
                            "E_CHARACTER_FIND_TYPE",
                            "character search range arguments must be integers",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::ArrayFind(expression) => {
                    let crate::ArrayFindExpr {
                        target,
                        value,
                        start,
                        end,
                        complete,
                        ..
                    } = expression.as_ref();
                    self.target(target, span);
                    self.expression(value, span);
                    self.optional_expression(start, span);
                    self.optional_expression(end, span);
                    self.optional_expression(complete, span);
                    let Some(layout) = self.program.variable_layouts.get(target.variable as usize)
                    else {
                        depth += 1;
                        continue;
                    };
                    let rank_valid = layout.dimensions.len() == 1
                        && if layout.character {
                            target.indices.len() <= 2
                        } else {
                            target.indices.len() <= 1
                        };
                    let type_valid = self
                        .expression_type(value)
                        .is_none_or(|value_type| value_type == layout.value_type);
                    if !rank_valid || !type_valid {
                        self.error(
                            "E_ARRAY_FIND_TYPE",
                            "array search target and value have incompatible types or rank",
                            span,
                        );
                    }
                    for argument in [start, end, complete].into_iter().flatten() {
                        self.value_type(
                            argument,
                            Some(ValueType::Integer),
                            "E_ARRAY_FIND_TYPE",
                            "array search range and complete-match arguments must be integers",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::DynamicVariable(expression) => {
                    self.expression(&expression.name, span);
                    self.value_type(
                        &expression.name,
                        Some(ValueType::String),
                        "E_DYNAMIC_VARIABLE_TYPE",
                        "dynamic variable name must be a string",
                        span,
                    );
                    self.optional_expression(&expression.value, span);
                    if matches!(expression.operation, crate::DynamicVariableOperation::Set)
                        != expression.value.is_some()
                    {
                        self.error(
                            "E_DYNAMIC_VARIABLE_ARGS",
                            "SETVAR requires a value and GETVAR/GETVARS do not accept one",
                            span,
                        );
                    }
                    depth += 1;
                }
                ExprOp::DynamicVarSet(expression) => {
                    let crate::DynamicVarSetExpr {
                        name,
                        value,
                        set_all_dimensions,
                        start,
                        end,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.value_type(
                        name,
                        Some(ValueType::String),
                        "E_VARSETEX_TYPE",
                        "VARSETEX variable name must be a string",
                        span,
                    );
                    self.optional_expression(value, span);
                    for argument in [set_all_dimensions, start, end] {
                        self.optional_expression(argument, span);
                        if let Some(argument) = argument {
                            self.value_type(
                                argument,
                                Some(ValueType::Integer),
                                "E_VARSETEX_TYPE",
                                "VARSETEX range arguments must be integers",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::DynamicMethod(expression) => {
                    let crate::DynamicMethodExpr {
                        string_result,
                        name,
                        fallback,
                        arguments,
                    } = expression.as_ref();
                    self.expression(name, span);
                    self.value_type(
                        name,
                        Some(ValueType::String),
                        "E_GETMETH_TYPE",
                        "GETMETH function name must be a string",
                        span,
                    );
                    self.optional_expression(fallback, span);
                    if let Some(fallback) = fallback {
                        self.value_type(
                            fallback,
                            Some(if *string_result {
                                ValueType::String
                            } else {
                                ValueType::Integer
                            }),
                            "E_GETMETH_TYPE",
                            "GETMETH fallback type does not match its return type",
                            span,
                        );
                    }
                    self.optional_expressions(arguments, span);
                    depth += 1;
                }
                ExprOp::EnumerateNames(expression) => {
                    let EnumerateNamesExpr {
                        registry,
                        keyword,
                        output,
                        ..
                    } = expression.as_ref();
                    let label = match registry {
                        crate::NameRegistry::Function => "ENUMFUNC",
                        crate::NameRegistry::Macro => "ENUMMACRO",
                        crate::NameRegistry::Variable => "ENUMVAR",
                    };
                    self.expression(keyword, span);
                    self.value_type(
                        keyword,
                        Some(ValueType::String),
                        "E_ENUMNAME_TYPE",
                        "name enumeration keyword must be a string",
                        span,
                    );
                    if let Some(output) = output {
                        self.target(output, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(output.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::String
                                    && !layout.character
                                    && !layout.constant
                                    && output.indices.is_empty()
                                    && (layout.reference || layout.dimensions.len() == 1)
                            });
                        if !valid {
                            self.error(
                                "E_ENUMNAME_OUTPUT",
                                format!(
                                    "{label} output must be a mutable one-dimensional string array"
                                ),
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::EnumerateFiles(expression) => {
                    let EnumerateFilesExpr {
                        directory,
                        pattern,
                        recursive,
                        output,
                    } = expression.as_ref();
                    self.expression(directory, span);
                    self.value_type(
                        directory,
                        Some(ValueType::String),
                        "E_ENUMFILES_DIRECTORY_TYPE",
                        "ENUMFILES directory must be a string",
                        span,
                    );
                    self.optional_expression(pattern, span);
                    if let Some(pattern) = pattern {
                        self.value_type(
                            pattern,
                            Some(ValueType::String),
                            "E_ENUMFILES_PATTERN_TYPE",
                            "ENUMFILES pattern must be a string",
                            span,
                        );
                    }
                    self.optional_expression(recursive, span);
                    if let Some(recursive) = recursive {
                        self.value_type(
                            recursive,
                            Some(ValueType::Integer),
                            "E_ENUMFILES_RECURSIVE_TYPE",
                            "ENUMFILES recursive option must be an integer",
                            span,
                        );
                    }
                    if let Some(output) = output {
                        self.target(output, span);
                        let valid = self
                            .program
                            .variable_layouts
                            .get(output.variable as usize)
                            .map_or(self.allow_runtime_ids, |layout| {
                                layout.value_type == ValueType::String
                                    && !layout.character
                                    && !layout.constant
                                    && output.indices.is_empty()
                                    && (layout.reference || layout.dimensions.len() == 1)
                            });
                        if !valid {
                            self.error(
                                "E_ENUMFILES_OUTPUT",
                                "ENUMFILES output must be a mutable one-dimensional string array",
                                span,
                            );
                        }
                    }
                    depth += 1;
                }
                ExprOp::Function(expression) => {
                    self.function(expression.function, span);
                    for (index, argument) in expression.arguments.iter().enumerate() {
                        let is_reference = self
                            .program
                            .functions
                            .get(expression.function as usize)
                            .and_then(|function| function.parameters.get(index))
                            .and_then(|parameter| {
                                self.program
                                    .variable_layouts
                                    .get(parameter.target.variable as usize)
                            })
                            .is_some_and(|layout| layout.reference);
                        if is_reference {
                            if let Some(variable) =
                                argument.as_ref().and_then(reference_argument_variable)
                            {
                                self.variable(variable, span);
                            } else if let Some(argument) = argument {
                                self.expression(argument, span);
                            }
                        } else if let Some(argument) = argument {
                            self.expression(argument, span);
                        }
                    }
                    self.function_kind(expression.function, true, span);
                    self.function_arguments(expression.function, &expression.arguments, span);
                    depth += 1;
                }
                ExprOp::Format(expression) => {
                    self.expression(&expression.value, span);
                    self.expression(&expression.width, span);
                    depth += 1;
                }
                ExprOp::LogicalAnd(right)
                | ExprOp::LogicalOr(right)
                | ExprOp::LogicalNand(right)
                | ExprOp::LogicalNor(right) => {
                    self.require_depth(depth, 1, span);
                    self.expression(right, span);
                }
                ExprOp::Ternary(expression) => {
                    self.require_depth(depth, 1, span);
                    self.expression(&expression.yes, span);
                    self.expression(&expression.no, span);
                    if let (Some(yes), Some(no)) = (
                        self.expression_type(&expression.yes),
                        self.expression_type(&expression.no),
                    ) && yes != no
                    {
                        self.error(
                            "E_VERIFY_TERNARY_TYPE",
                            format!(
                                "ternary branches must have the same type: got {yes:?} and {no:?}"
                            ),
                            span,
                        );
                    }
                }
                ExprOp::BinaryRightFirst(expression) => {
                    if !matches!(expression.operation, BinaryOp::Div | BinaryOp::Rem) {
                        self.error(
                            "E_VERIFY_BINARY_ORDER",
                            "right-first binary operation must be division or remainder",
                            span,
                        );
                    }
                    self.require_depth(depth, 1, span);
                    self.expression(&expression.left, span);
                }
                ExprOp::Unary(_) => self.require_depth(depth, 1, span),
                ExprOp::TranslateAll { .. } => self.require_depth(depth, 1, span),
                ExprOp::Binary(_) => {
                    self.require_depth(depth, 2, span);
                    depth -= 1;
                }
                ExprOp::Int(_) => depth += 1,
            }
        }
        if self.expression_too_deep {
            return;
        }
        if depth != 1 {
            self.error(
                "E_VERIFY_EXPR_RESULT",
                format!("expression leaves {depth} values on the stack"),
                span,
            );
        }
        let info = self.expression_type_info(code);
        if info.invalid_binary {
            self.error(
                "E_VERIFY_BINARY_TYPE",
                "binary operator operands have incompatible types",
                span,
            );
        }
        if info.invalid_integer_operand {
            self.error(
                "E_VERIFY_INTEGER_OPERAND_TYPE",
                "logical and unary operators and ternary conditions require integer operands",
                span,
            );
        }
    }

    fn target(&mut self, target: &VariableTarget, span: Span) {
        self.variable(target.variable, span);
        self.expressions(&target.indices, span);
        self.rank(target.variable, target.indices.len(), span);
    }

    fn assignment_target(&mut self, target: &VariableTarget, span: Span) {
        self.target(target, span);
        self.require_full_array_index(target.variable, target.indices.len(), span);
    }

    fn builtin_implementation(&mut self, spec: &BuiltinSpec, span: Span) {
        if matches!(
            spec.implementation,
            BuiltinImplementation::Supported | BuiltinImplementation::Partial
        ) {
            return;
        }
        self.error(
            "E_VERIFY_BUILTIN_IMPLEMENTATION",
            format!(
                "builtin {} is {:?} in the active runtime",
                spec.name, spec.implementation
            ),
            span,
        );
    }

    fn xml_mutation_target(
        &mut self,
        target: &VariableTarget,
        error: &'static str,
        name: &str,
        span: Span,
    ) {
        self.target(target, span);
        let Some(layout) = self.program.variable_layouts.get(target.variable as usize) else {
            return;
        };
        let rank = layout.dimensions.len() + usize::from(layout.character);
        let scalar = target.indices.len() == rank || (rank == 1 && target.indices.is_empty());
        if layout.value_type != ValueType::String
            || layout.constant
            || layout.computed != crate::ComputedVariable::None
            || !scalar
        {
            self.error(
                error,
                format!("{name} string source must be a mutable scalar string variable"),
                span,
            );
        }
    }

    fn color_matrix(
        &mut self,
        target: &VariableTarget,
        error: &'static str,
        name: &str,
        span: Span,
    ) {
        self.target(target, span);
        let Some(layout) = self.program.variable_layouts.get(target.variable as usize) else {
            return;
        };
        let valid_rank = if layout.character {
            layout.dimensions.len() == 2
        } else {
            matches!(layout.dimensions.len(), 2 | 3)
        };
        if layout.value_type != ValueType::Integer
            || layout.dynamic
            || layout.computed != crate::ComputedVariable::None
            || !valid_rank
        {
            self.error(
                error,
                format!("{name} color matrix must be a static integer 2D or 3D array"),
                span,
            );
        }
    }

    fn rank(&mut self, variable: u32, indices: usize, span: Span) {
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            return;
        };
        if layout.dynamic {
            return;
        }
        let rank = layout.dimensions.len() + usize::from(layout.character);
        if indices > rank {
            self.error(
                "E_VERIFY_VARIABLE_RANK",
                format!("variable {variable} accepts at most {rank} indices, got {indices}"),
                span,
            );
        }
    }

    fn require_full_array_index(&mut self, variable: u32, indices: usize, span: Span) {
        let Some(layout) = self.program.variable_layouts.get(variable as usize) else {
            return;
        };
        if layout.dynamic || layout.dimensions.len() <= 1 {
            return;
        }
        let rank = layout.dimensions.len() + usize::from(layout.character);
        if indices < rank {
            self.error(
                "E_VERIFY_VARIABLE_INDEX",
                format!("variable {variable} requires all {rank} indices, got {indices}"),
                span,
            );
        }
    }

    fn expressions(&mut self, expressions: &[ExprCode], span: Span) {
        for expression in expressions {
            self.expression(expression, span);
        }
    }

    fn optional_expression<T>(&mut self, expression: &Option<T>, span: Span)
    where
        T: std::borrow::Borrow<ExprCode>,
    {
        if let Some(expression) = expression {
            self.expression(expression.borrow(), span);
        }
    }

    fn optional_expressions(&mut self, expressions: &[Option<ExprCode>], span: Span) {
        for expression in expressions.iter().flatten() {
            self.expression(expression, span);
        }
    }

    fn builtin_arguments(
        &mut self,
        name: &str,
        forms: &[BuiltinFormSpec],
        arguments: &[ExprCode],
        span: Span,
    ) {
        let types = arguments
            .iter()
            .map(|argument| self.expression_type(argument))
            .collect::<Vec<_>>();
        if name == "TR_NAME" {
            let table_type = types.first().copied().flatten();
            if table_type != Some(ValueType::String)
                && !(self.allow_runtime_ids && table_type.is_none())
            {
                self.error(
                    "E_TR_NAME_TABLE_TYPE",
                    "TR_NAME first argument must be a table name or string-valued variable",
                    span,
                );
                return;
            }
            let key_type = types.get(1).copied().flatten();
            if !(matches!(key_type, Some(ValueType::Integer | ValueType::String))
                || self.allow_runtime_ids && key_type.is_none())
            {
                self.error(
                    "E_TR_NAME_KEY_TYPE",
                    "TR_NAME key must be a string or integer",
                    span,
                );
                return;
            }
        }
        let matching_arity = forms.iter().filter(|form| {
            matches!(form.kind, BuiltinKind::Expression | BuiltinKind::Hybrid)
                && arguments.len() >= usize::from(form.min_arity)
                && form
                    .max_arity
                    .is_none_or(|maximum| arguments.len() <= usize::from(maximum))
        });
        if matching_arity
            .clone()
            .any(|form| form_accepts(form, &types))
        {
            return;
        }
        if matching_arity.count() != 0 {
            self.error(
                "E_BUILTIN_TYPE",
                format!("{name} arguments do not match its documented types"),
                span,
            );
        }
    }

    fn expression_type(&self, code: &ExprCode) -> Option<ValueType> {
        self.expression_type_with_binary_check(code).0
    }

    fn expression_type_with_binary_check(&self, code: &ExprCode) -> (Option<ValueType>, bool) {
        let info = self.expression_type_info(code);
        (info.value_type, info.invalid_binary)
    }

    fn expression_type_info(&self, code: &ExprCode) -> ExpressionTypeInfo {
        if self.expression_too_deep {
            return ExpressionTypeInfo::default();
        }
        infer_expression_type_cached(
            code,
            &|variable| {
                self.program
                    .variable_layouts
                    .get(variable as usize)
                    .map(|layout| layout.value_type)
            },
            &|function| {
                self.program
                    .functions
                    .get(function as usize)
                    .and_then(|function| function.return_type)
            },
            self.mixed_addition,
            0,
            &mut self.expression_types.borrow_mut(),
        )
    }

    fn function_kind(&mut self, function: u32, expression: bool, span: Span) {
        let Some(target) = self.program.functions.get(function as usize) else {
            return;
        };
        if target.return_type.is_some() != expression {
            self.error(
                "E_VERIFY_CALL_KIND",
                format!(
                    "{} is a {} function but is used as a {} call",
                    target.name,
                    if target.return_type.is_some() {
                        "value"
                    } else {
                        "statement"
                    },
                    if expression { "value" } else { "statement" }
                ),
                span,
            );
        }
    }

    fn function_arguments(&mut self, function: u32, arguments: &[Option<ExprCode>], span: Span) {
        let Some(target) = self.program.functions.get(function as usize) else {
            return;
        };
        let name = target.name.clone();
        let optional_arguments = self
            .program
            .project_config
            .runtime_flag("CompatiFuncArgOptional");
        let auto_convert = self
            .program
            .project_config
            .runtime_flag("CompatiFuncArgAutoConvert");
        if arguments.len() > target.parameters.len() {
            self.error(
                "E_VERIFY_CALL_ARG_COUNT",
                format!(
                    "{name} accepts at most {} arguments, got {}",
                    target.parameters.len(),
                    arguments.len()
                ),
                span,
            );
        }
        for (index, parameter) in target.parameters.iter().enumerate() {
            let argument = arguments.get(index).and_then(Option::as_ref);
            let Some(layout) = self
                .program
                .variable_layouts
                .get(parameter.target.variable as usize)
            else {
                continue;
            };
            if layout.reference {
                let Some(argument) = argument else {
                    self.error(
                        "E_VERIFY_CALL_REF_REQUIRED",
                        format!("{name} reference argument {} cannot be omitted", index + 1),
                        span,
                    );
                    continue;
                };
                let Some(variable) = reference_argument_variable(argument) else {
                    self.error(
                        "E_VERIFY_CALL_REF_VARIABLE",
                        format!(
                            "{name} reference argument {} must be an array variable",
                            index + 1
                        ),
                        span,
                    );
                    continue;
                };
                let Some(actual) = self.program.variable_layouts.get(variable as usize) else {
                    continue;
                };
                if actual.character
                    || actual.constant
                    || actual.computed != crate::ComputedVariable::None
                    || actual.dimensions.is_empty()
                {
                    self.error(
                        "E_VERIFY_CALL_REF_SOURCE",
                        format!(
                            "{name} reference argument {} cannot bind this variable",
                            index + 1
                        ),
                        span,
                    );
                } else if actual.value_type != layout.value_type
                    || actual.dimensions.len() != layout.dimensions.len()
                {
                    self.error(
                        "E_VERIFY_CALL_REF_TYPE",
                        format!(
                            "{name} reference argument {} has incompatible type or rank",
                            index + 1
                        ),
                        span,
                    );
                }
            } else if let Some(argument) = argument {
                if let Some(actual) = self.expression_type(argument)
                    && actual != layout.value_type
                    && !(auto_convert
                        && actual == ValueType::Integer
                        && layout.value_type == ValueType::String)
                {
                    self.error(
                        "E_VERIFY_CALL_ARG_TYPE",
                        format!(
                            "{name} argument {} is {actual:?}, expected {:?}",
                            index + 1,
                            layout.value_type
                        ),
                        span,
                    );
                }
            } else if parameter.default.is_none() && !optional_arguments {
                self.error(
                    "E_VERIFY_CALL_ARG_OMITTED",
                    format!("{name} argument {} cannot be omitted", index + 1),
                    span,
                );
            }
        }
    }

    fn target_type(&self, target: &VariableTarget) -> Option<ValueType> {
        self.program
            .variable_layouts
            .get(target.variable as usize)
            .map(|layout| layout.value_type)
    }

    fn value_type(
        &mut self,
        value: &ExprCode,
        expected: Option<ValueType>,
        code: &'static str,
        message: &'static str,
        span: Span,
    ) {
        if let (Some(actual), Some(expected)) = (self.expression_type(value), expected)
            && actual != expected
        {
            self.error(
                code,
                format!("{message}: got {actual:?}, expected {expected:?}"),
                span,
            );
        }
    }

    fn variable(&mut self, variable: u32, span: Span) {
        if !self.allow_runtime_ids && variable as usize >= self.program.variables.len() {
            self.error(
                "E_VERIFY_VARIABLE_ID",
                format!("invalid variable id {variable}"),
                span,
            );
        }
    }

    fn function(&mut self, function: u32, span: Span) {
        if !self.allow_runtime_ids && function as usize >= self.program.functions.len() {
            self.error(
                "E_VERIFY_FUNCTION_TARGET",
                format!("invalid function id {function}"),
                span,
            );
        }
    }

    fn jump(&mut self, target: u32, function: &Function, span: Span) {
        if target < function.entry || target >= function.end {
            self.error(
                "E_VERIFY_JUMP_TARGET",
                format!(
                    "jump target {target} leaves function range {}..{}",
                    function.entry, function.end
                ),
                span,
            );
        }
    }

    fn require_depth(&mut self, depth: i32, required: i32, span: Span) {
        if depth < required {
            self.error(
                "E_VERIFY_EXPR_STACK",
                format!("expression requires stack depth {required}, got {depth}"),
                span,
            );
        }
    }

    fn span(&mut self, span: Span) {
        if span.source as usize >= self.program.sources.len() {
            self.error(
                "E_VERIFY_SOURCE_ID",
                format!("invalid source id {}", span.source),
                span,
            );
        }
    }

    fn function_span(&self, function: &Function) -> Span {
        function.span
    }

    fn error(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.diagnostics
            .push(Diagnostic::error(code, message.into(), span));
    }
}

fn reference_argument_variable(argument: &ExprCode) -> Option<u32> {
    match argument.as_slice() {
        [ExprOp::Load(variable)] => Some(*variable),
        [ExprOp::LoadIndexed(expression)] => Some(expression.variable),
        _ => None,
    }
}

fn array_row_reference_rank(
    layout: &crate::VariableLayout,
    target: &crate::VariableTarget,
) -> bool {
    if layout.character {
        if layout.dimensions.len() == 1 {
            target.indices.len() <= 2
        } else {
            target.indices.len() == layout.dimensions.len() + 1
        }
    } else if layout.dimensions.len() == 1 {
        target.indices.len() <= 1
    } else {
        target.indices.len() == layout.dimensions.len()
    }
}

fn character_array_reference_rank(
    layout: &crate::VariableLayout,
    target: &crate::VariableTarget,
) -> bool {
    if layout.dimensions.is_empty() {
        target.indices.len() <= 1
    } else if layout.dimensions.len() == 1 {
        target.indices.len() <= 2
    } else {
        target.indices.len() == layout.dimensions.len() + 1
    }
}

fn binary_type(
    operation: BinaryOp,
    left: Option<ValueType>,
    right: Option<ValueType>,
) -> Option<ValueType> {
    use BinaryOp::*;

    match (operation, left?, right?) {
        (Add, ValueType::Integer, ValueType::Integer)
        | (Sub | Div | Rem, ValueType::Integer, ValueType::Integer)
        | (
            Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual,
            ValueType::Integer,
            ValueType::Integer,
        )
        | (
            BitAnd | BitOr | BitXor | ShiftLeft | ShiftRight | LogicalAnd | LogicalOr | LogicalXor
            | LogicalNand | LogicalNor,
            ValueType::Integer,
            ValueType::Integer,
        ) => Some(ValueType::Integer),
        (Add, ValueType::String, ValueType::String) => Some(ValueType::String),
        (
            Equal | NotEqual | Less | LessEqual | Greater | GreaterEqual,
            ValueType::String,
            ValueType::String,
        ) => Some(ValueType::Integer),
        (Mul, ValueType::Integer, ValueType::Integer) => Some(ValueType::Integer),
        (Mul, ValueType::String, ValueType::Integer)
        | (Mul, ValueType::Integer, ValueType::String) => Some(ValueType::String),
        _ => None,
    }
}

fn form_accepts(form: &BuiltinFormSpec, arguments: &[Option<ValueType>]) -> bool {
    let types_match = arguments.iter().enumerate().all(|(index, actual)| {
        let parameter = form.parameters.get(index).or_else(|| {
            form.parameters
                .last()
                .filter(|parameter| parameter.variadic)
        });
        let Some(expected) =
            parameter.and_then(|parameter| builtin_value_type(parameter.value_type))
        else {
            return true;
        };
        actual.is_none_or(|actual| actual == expected)
    });
    if !types_match || !form.same_type {
        return types_match;
    }
    let mut known = arguments.iter().flatten();
    let Some(first) = known.next() else {
        return true;
    };
    known.all(|value| value == first)
}

fn builtin_value_type(value: BuiltinValueType) -> Option<ValueType> {
    match value {
        BuiltinValueType::Integer => Some(ValueType::Integer),
        BuiltinValueType::String => Some(ValueType::String),
        _ => None,
    }
}
