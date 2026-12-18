use super::{
    Compiler,
    declaration::{
        DeclarationValue, MAX_FOLDED_STRING_BYTES, fold_binary as fold_declaration_binary,
    },
};
use crate::NameMap;
use std::collections::{HashMap, HashSet};

const MAX_CONSTANT_FOLD_DEPTH: usize = 1024;
const MAX_CONSTANT_CACHE_BYTES: usize = 64 * 1024 * 1024;
type ConstantKey = (crate::VariableId, usize);
pub(super) type ConstantValues = HashMap<ConstantKey, DeclarationValue>;

fn utf16_payload(value: &crate::EraString) -> Option<String> {
    let crate::EraString::Utf16(units) = value else {
        return None;
    };
    let len = units.len().checked_mul(4)?;
    if len > MAX_FOLDED_STRING_BYTES.saturating_mul(2) {
        return None;
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut payload = String::with_capacity(len);
    for unit in units.iter().copied() {
        for shift in [12, 8, 4, 0] {
            payload.push(char::from(HEX[((unit >> shift) & 15) as usize]));
        }
    }
    Some(payload)
}

struct DeferredConstants<'a> {
    eligible: &'a HashSet<crate::VariableId>,
    blocked: &'a HashSet<ConstantKey>,
    pending: Option<(ConstantKey, bool)>,
}

#[derive(Default)]
struct FoldTranslation {
    // The outer option denotes whether the prior translation is known.
    last_ret: Option<Option<String>>,
}

fn fold_translation_replace(text: &str, from: &str, to: &str, work: &mut usize) -> Option<String> {
    if from.is_empty() {
        return Some(text.to_owned());
    }
    let count = text.match_indices(from).count();
    let length = text
        .len()
        .checked_sub(count.checked_mul(from.len())?)?
        .checked_add(count.checked_mul(to.len())?)?;
    *work = work.checked_add(length)?;
    (length <= MAX_FOLDED_STRING_BYTES && *work <= MAX_CONSTANT_CACHE_BYTES)
        .then(|| text.replace(from, to))
}

fn fold_translation_stripped(text: &str) -> Option<String> {
    static DIGIT: std::sync::OnceLock<brera_regex::CompiledRegex> = std::sync::OnceLock::new();
    let mut stripped = String::with_capacity(text.len());
    let mut digits = HashMap::new();
    for character in text.chars() {
        if character.is_ascii_digit() {
            continue;
        }
        if !character.is_ascii() && (character as u32) <= 0xffff {
            let regex = DIGIT.get_or_init(|| {
                brera_regex::compile_regex_utf16(&crate::EraString::from(r"^\d$"))
                    .expect("valid Unicode digit expression")
            });
            let digit = if let Some(&digit) = digits.get(&character) {
                digit
            } else {
                let text =
                    brera_regex::encode_regex_text(&crate::EraString::from(character.to_string()));
                let digit = regex.find(&text).ok()?.is_some();
                digits.insert(character, digit);
                digit
            };
            if digit {
                continue;
            }
        }
        if !matches!(character, '【' | '】' | '[' | ']' | '『' | '』') {
            stripped.push(character);
        }
    }
    Some(stripped.replace("LV", ""))
}

fn constant_fold_cost(code: &crate::ExprCode, limit: usize) -> Option<usize> {
    let mut pending = vec![code];
    let mut cost = 0_usize;
    while let Some(code) = pending.pop() {
        cost = cost.checked_add(code.len().max(1))?;
        if cost > limit {
            return None;
        }
        for operation in code {
            match operation {
                crate::ExprOp::LoadIndexed(value) => pending.extend(value.indices.iter()),
                crate::ExprOp::Builtin(value) => pending.extend(value.arguments.iter()),
                crate::ExprOp::BinaryRightFirst(value) => pending.push(&value.left),
                crate::ExprOp::GetNum(value) => {
                    pending.push(&value.key);
                    pending.extend(value.dimension.iter());
                }
                crate::ExprOp::LogicalAnd(value)
                | crate::ExprOp::LogicalOr(value)
                | crate::ExprOp::LogicalNand(value)
                | crate::ExprOp::LogicalNor(value) => pending.push(value),
                crate::ExprOp::Ternary(value) => {
                    pending.push(&value.yes);
                    pending.push(&value.no);
                }
                _ => {}
            }
            if pending.len() > MAX_CONSTANT_CACHE_BYTES / std::mem::size_of::<&crate::ExprCode>() {
                return None;
            }
        }
    }
    Some(cost)
}

impl Compiler {
    fn validate_initializer_builtin_values(
        &self,
        builtin: u32,
        arguments: &[crate::Value],
    ) -> Result<(), String> {
        let Some(spec) = crate::BUILTINS.get(builtin as usize) else {
            return Err("calls an unknown builtin".into());
        };
        let types = arguments
            .iter()
            .map(|argument| match argument {
                crate::Value::Int(_) => Some(crate::ValueType::Integer),
                crate::Value::Text(_) => Some(crate::ValueType::String),
                crate::Value::Empty => None,
            })
            .collect::<Vec<_>>();
        if self.builtin_form_accepts(spec, &types) {
            return Ok(());
        }
        Err(format!(
            "{} arguments do not match its documented types",
            spec.name
        ))
    }

    fn builtin_form_accepts(
        &self,
        spec: &crate::BuiltinSpec,
        arguments: &[Option<crate::ValueType>],
    ) -> bool {
        spec.forms.iter().any(|form| {
            matches!(
                form.kind,
                crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
            ) && arguments.len() >= usize::from(form.min_arity)
                && form
                    .max_arity
                    .is_none_or(|maximum| arguments.len() <= usize::from(maximum))
                && arguments.iter().enumerate().all(|(index, argument)| {
                    let parameter = form.parameters.get(index).or_else(|| {
                        form.parameters
                            .last()
                            .filter(|parameter| parameter.variadic)
                    });
                    let Some(parameter) = parameter else {
                        return true;
                    };
                    argument.is_none_or(|argument| match parameter.value_type {
                        crate::BuiltinValueType::Integer => argument == crate::ValueType::Integer,
                        crate::BuiltinValueType::String => argument == crate::ValueType::String,
                        _ => true,
                    })
                })
                && (!form.same_type
                    || arguments
                        .windows(2)
                        .all(|pair| pair[0].is_none() || pair[1].is_none() || pair[0] == pair[1]))
        })
    }

    fn initializer_expression_type_with_binary_check(
        &self,
        code: &crate::ExprCode,
    ) -> (Option<crate::ValueType>, bool) {
        let info = self.initializer_expression_type_info(code);
        (
            info.value_type,
            info.invalid_binary
                || info.nested_invalid_binary
                || info.invalid_ternary
                || info.invalid_integer_operand,
        )
    }

    fn initializer_expression_type_info(
        &self,
        code: &crate::ExprCode,
    ) -> brera_model::__internal::ExpressionTypeInfo {
        brera_model::__internal::infer_expression_type_with(
            code,
            &|variable| {
                self.variables
                    .get(variable)
                    .and_then(|name| self.declaration_layouts.get(name))
                    .map(|layout| layout.value_type)
            },
            &|_| None,
        )
    }

    pub(super) fn validate_initializer_builtin_types(
        &self,
        code: &crate::ExprCode,
    ) -> Result<(), &'static str> {
        if self
            .initializer_expression_type_info(code)
            .invalid_integer_operand
        {
            return Err("contains incompatible expression operand types");
        }
        for operation in code {
            match operation {
                crate::ExprOp::Builtin(expression) => {
                    let Some(spec) = crate::BUILTINS.get(expression.builtin as usize) else {
                        return Err("calls an unknown builtin");
                    };
                    let mut invalid_binary = false;
                    let types = expression
                        .arguments
                        .iter()
                        .map(|argument| {
                            let (value_type, invalid) =
                                self.initializer_expression_type_with_binary_check(argument);
                            invalid_binary |= invalid;
                            value_type
                        })
                        .collect::<Vec<_>>();
                    if invalid_binary || !self.builtin_form_accepts(spec, &types) {
                        return Err("calls a builtin with incompatible argument types");
                    }
                    for argument in &expression.arguments {
                        self.validate_initializer_builtin_types(argument)?;
                    }
                }
                crate::ExprOp::LoadIndexed(expression) => {
                    for index in &expression.indices {
                        self.validate_initializer_builtin_types(index)?;
                    }
                }
                crate::ExprOp::BinaryRightFirst(expression) => {
                    self.validate_initializer_builtin_types(&expression.left)?;
                }
                crate::ExprOp::GetNum(expression) => {
                    self.validate_initializer_builtin_types(&expression.key)?;
                    if let Some(dimension) = &expression.dimension {
                        self.validate_initializer_builtin_types(dimension)?;
                    }
                }
                crate::ExprOp::Format(expression) => {
                    self.validate_initializer_builtin_types(&expression.value)?;
                    self.validate_initializer_builtin_types(&expression.width)?;
                }
                crate::ExprOp::LogicalAnd(value)
                | crate::ExprOp::LogicalOr(value)
                | crate::ExprOp::LogicalNand(value)
                | crate::ExprOp::LogicalNor(value) => {
                    self.validate_initializer_builtin_types(value)?;
                }
                crate::ExprOp::Ternary(expression) => {
                    self.validate_initializer_builtin_types(&expression.yes)?;
                    self.validate_initializer_builtin_types(&expression.no)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn rewrite_initializer_aliases(
        &mut self,
        code: &mut crate::ExprCode,
        aliases: &NameMap<String, u32>,
        dynamic: bool,
    ) {
        for operation in code.iter_mut() {
            match operation {
                crate::ExprOp::Builtin(expression) => {
                    if expression.builtin == crate::builtin_id::VARSIZE
                        && let Some(argument) = expression.arguments.first()
                    {
                        let name = match argument.as_slice() {
                            [crate::ExprOp::String(id) | crate::ExprOp::LiteralString(id)] => {
                                self.strings.get(*id).map(str::to_owned)
                            }
                            _ if dynamic => self
                                .fold_declaration_initializer(argument)
                                .ok()
                                .flatten()
                                .map(|value| value.as_era_string().to_string_lossy()),
                            _ => None,
                        };
                        if let Some(name) = name
                            && let Some(variable) = aliases.get(&self.variable_name_key(&name))
                            && let Some(name) = self.variables.get(*variable).map(str::to_owned)
                        {
                            let id = self.strings.intern(name);
                            if let Some(argument) = expression.arguments.first_mut()
                                && let [
                                    crate::ExprOp::String(value)
                                    | crate::ExprOp::LiteralString(value),
                                ] = argument.as_mut_slice()
                            {
                                *value = id;
                            } else if let Some(argument) = expression.arguments.first_mut() {
                                *argument = smallvec::smallvec![crate::ExprOp::String(id)];
                            }
                        }
                    }
                    for argument in &mut expression.arguments {
                        self.rewrite_initializer_aliases(argument, aliases, dynamic);
                    }
                }
                crate::ExprOp::LoadIndexed(expression) => {
                    for index in &mut expression.indices {
                        self.rewrite_initializer_aliases(index, aliases, dynamic);
                    }
                }
                crate::ExprOp::BinaryRightFirst(expression) => {
                    self.rewrite_initializer_aliases(&mut expression.left, aliases, dynamic);
                }
                crate::ExprOp::GetNum(expression) => {
                    self.rewrite_initializer_aliases(&mut expression.key, aliases, dynamic);
                    if let Some(dimension) = &mut expression.dimension {
                        self.rewrite_initializer_aliases(dimension, aliases, dynamic);
                    }
                }
                crate::ExprOp::Format(expression) => {
                    self.rewrite_initializer_aliases(&mut expression.value, aliases, dynamic);
                    self.rewrite_initializer_aliases(&mut expression.width, aliases, dynamic);
                }
                crate::ExprOp::LogicalAnd(value)
                | crate::ExprOp::LogicalOr(value)
                | crate::ExprOp::LogicalNand(value)
                | crate::ExprOp::LogicalNor(value) => {
                    self.rewrite_initializer_aliases(value, aliases, dynamic);
                }
                crate::ExprOp::Ternary(expression) => {
                    self.rewrite_initializer_aliases(&mut expression.yes, aliases, dynamic);
                    self.rewrite_initializer_aliases(&mut expression.no, aliases, dynamic);
                }
                _ => {}
            }
        }
    }

    pub(super) fn validate_runtime_declaration_initializer(
        &self,
        code: &crate::ExprCode,
        allow_getlinestr: bool,
    ) -> Result<(), &'static str> {
        let mut failure = None;
        crate::visit_builtin_calls(code, &mut |builtin| {
            if failure.is_some() {
                return;
            }
            let Some(spec) = crate::BUILTINS.get(builtin as usize) else {
                failure = Some("calls an unknown builtin");
                return;
            };
            if spec.suspension != crate::BuiltinSuspension::Never
                && !(allow_getlinestr && spec.id == crate::builtin_id::GETLINESTR)
            {
                failure = Some("calls a suspending builtin");
            }
        });
        if failure.is_none() {
            crate::visit_function_calls(code, &mut |_| {
                failure = Some("cannot call a user-defined function");
            });
        }
        failure.map_or(Ok(()), Err)
    }

    pub(super) fn validate_declaration_initializer(
        &self,
        code: &crate::ExprCode,
    ) -> Result<(), &'static str> {
        fn nested(compiler: &Compiler, code: &crate::ExprCode) -> Result<(), &'static str> {
            compiler.validate_declaration_initializer(code)
        }

        for operation in code {
            match operation {
                crate::ExprOp::Int(_)
                | crate::ExprOp::String(_)
                | crate::ExprOp::LiteralString(_)
                | crate::ExprOp::Utf16String(_)
                | crate::ExprOp::Unary(_)
                | crate::ExprOp::Binary(_) => {}
                crate::ExprOp::BinaryRightFirst(expression) => {
                    nested(self, &expression.left)?;
                }
                crate::ExprOp::Load(variable) => {
                    if !self.initializer_variable_is_constant(*variable) {
                        return Err("depends on a mutable or unresolved variable");
                    }
                }
                crate::ExprOp::LoadIndexed(expression) => {
                    if !self.initializer_variable_is_constant(expression.variable) {
                        return Err("depends on a mutable or unresolved variable");
                    }
                    for index in &expression.indices {
                        nested(self, index)?;
                    }
                }
                crate::ExprOp::Builtin(expression) => {
                    let Some(spec) = crate::BUILTINS.get(expression.builtin as usize) else {
                        return Err("calls an unknown builtin");
                    };
                    if spec.constant_evaluation == crate::BuiltinConstantEvaluation::Never {
                        return Err("calls a runtime-only builtin");
                    }
                    for argument in &expression.arguments {
                        nested(self, argument)?;
                    }
                    if spec.constant_evaluation == crate::BuiltinConstantEvaluation::Context
                        && !self
                            .initializer_context_builtin_is_constant(spec.id, &expression.arguments)
                    {
                        return Err("depends on runtime-only builtin context");
                    }
                }
                crate::ExprOp::GetNum(expression) => {
                    nested(self, &expression.key)?;
                    if let Some(dimension) = &expression.dimension {
                        nested(self, dimension)?;
                    }
                }
                crate::ExprOp::Format(expression) => {
                    nested(self, &expression.value)?;
                    nested(self, &expression.width)?;
                }
                crate::ExprOp::TranslateAll { .. } => {}
                crate::ExprOp::LogicalAnd(value)
                | crate::ExprOp::LogicalOr(value)
                | crate::ExprOp::LogicalNand(value)
                | crate::ExprOp::LogicalNor(value) => {
                    nested(self, value)?;
                }
                crate::ExprOp::Ternary(expression) => {
                    nested(self, &expression.yes)?;
                    nested(self, &expression.no)?;
                }
                crate::ExprOp::Function(_) => {
                    return Err("cannot call a user-defined function");
                }
                _ => return Err("contains a runtime-only operation"),
            }
        }
        Ok(())
    }

    fn initializer_variable_is_constant(&self, variable: crate::VariableId) -> bool {
        let Some(name) = self.variables.get(variable) else {
            return false;
        };
        if let Some(layout) = self.declaration_layouts.get(name) {
            return layout.constant;
        }
        (self.project_config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
            .then(|| crate::variable(name))
            .flatten()
            .is_some_and(|spec| spec.constant)
    }

    pub(super) fn fold_declaration_initializer(
        &self,
        code: &crate::ExprCode,
    ) -> Result<Option<DeclarationValue>, String> {
        self.fold_declaration_initializer_inner(
            code,
            &mut HashSet::new(),
            &ConstantValues::new(),
            None,
        )
    }

    pub(super) fn fold_dimension_initializer(
        &self,
        code: &crate::ExprCode,
        constants: &ConstantValues,
    ) -> Result<Option<DeclarationValue>, String> {
        self.fold_declaration_initializer_inner(code, &mut HashSet::new(), constants, None)
    }

    pub(super) fn dimension_constant_values(&self, names: &[String]) -> ConstantValues {
        self.resolve_global_constant_values(names, false).0
    }

    fn fold_declaration_initializer_inner(
        &self,
        code: &crate::ExprCode,
        visiting: &mut HashSet<ConstantKey>,
        constants: &ConstantValues,
        deferred: Option<&mut DeferredConstants<'_>>,
    ) -> Result<Option<DeclarationValue>, String> {
        self.fold_initializer_with_translation(
            code,
            visiting,
            constants,
            deferred,
            &mut FoldTranslation::default(),
            false,
        )
    }

    fn fold_initializer_with_translation(
        &self,
        code: &crate::ExprCode,
        visiting: &mut HashSet<ConstantKey>,
        constants: &ConstantValues,
        mut deferred: Option<&mut DeferredConstants<'_>>,
        translation: &mut FoldTranslation,
        translate_all: bool,
    ) -> Result<Option<DeclarationValue>, String> {
        let mut stack = Vec::new();
        for operation in code {
            match operation {
                crate::ExprOp::Int(value) => stack.push(DeclarationValue::Integer(*value)),
                crate::ExprOp::String(value) => {
                    let Some(value) = self.strings.get(*value) else {
                        return Err("contains an invalid string id".into());
                    };
                    stack.push(DeclarationValue::String(value.to_owned().into()));
                }
                crate::ExprOp::Utf16String(value) => {
                    let units = self
                        .strings
                        .get(*value)
                        .and_then(crate::__internal::utf16_string_units)
                        .ok_or("contains an invalid UTF-16 string id")?;
                    stack.push(DeclarationValue::String(crate::EraString::from_utf16(
                        units,
                    )));
                }
                crate::ExprOp::LiteralString(value) => {
                    let Some(value) = self.strings.get(*value) else {
                        return Err("contains an invalid string id".into());
                    };
                    let value = DeclarationValue::String(value.to_owned().into());
                    let Some(value) = self.fold_translate_read(value, translation, translate_all)
                    else {
                        return Ok(None);
                    };
                    stack.push(value);
                }
                crate::ExprOp::Load(variable) => {
                    if visiting.len() >= MAX_CONSTANT_FOLD_DEPTH || !visiting.insert((*variable, 0))
                    {
                        return Ok(None);
                    }
                    let value = self.declaration_constant_value(
                        *variable,
                        0,
                        visiting,
                        constants,
                        false,
                        deferred.as_deref_mut(),
                    );
                    visiting.remove(&(*variable, 0));
                    let Some(value) = value else {
                        return Ok(None);
                    };
                    let Some(value) = self.fold_translate_read(value, translation, translate_all)
                    else {
                        return Ok(None);
                    };
                    stack.push(value);
                }
                crate::ExprOp::LoadIndexed(expression) if expression.indices.len() == 1 => {
                    let Some(DeclarationValue::Integer(index)) = self
                        .fold_initializer_with_translation(
                            &expression.indices[0],
                            visiting,
                            constants,
                            deferred.as_deref_mut(),
                            translation,
                            translate_all,
                        )?
                    else {
                        return Ok(None);
                    };
                    let Ok(index) = usize::try_from(index) else {
                        return Err("uses a negative constant index".into());
                    };
                    if visiting.len() >= MAX_CONSTANT_FOLD_DEPTH
                        || !visiting.insert((expression.variable, index))
                    {
                        return Ok(None);
                    }
                    let value = self.declaration_constant_value(
                        expression.variable,
                        index,
                        visiting,
                        constants,
                        true,
                        deferred.as_deref_mut(),
                    );
                    visiting.remove(&(expression.variable, index));
                    let Some(value) = value else {
                        if self
                            .variables
                            .get(expression.variable)
                            .and_then(|name| self.declaration_layouts.get(name))
                            .is_some_and(|layout| {
                                layout.initial_values.is_empty()
                                    || layout.initial_values.get(index).is_some()
                            })
                        {
                            return Ok(None);
                        }
                        return Err("uses an out-of-range constant index".into());
                    };
                    let Some(value) = self.fold_translate_read(value, translation, translate_all)
                    else {
                        return Ok(None);
                    };
                    stack.push(value);
                }
                crate::ExprOp::Unary(operator) => {
                    let Some(value) = stack.pop() else {
                        return Err("has an invalid unary expression".into());
                    };
                    stack.push(match operator {
                        crate::UnaryOp::Pos => DeclarationValue::Integer(value.as_integer()),
                        crate::UnaryOp::Neg => {
                            DeclarationValue::Integer(value.as_integer().wrapping_neg())
                        }
                        crate::UnaryOp::Not => {
                            DeclarationValue::Integer(i64::from(!value.truthy()))
                        }
                        crate::UnaryOp::BitNot => DeclarationValue::Integer(!value.as_integer()),
                    });
                }
                crate::ExprOp::Binary(operator) => {
                    let Some(right) = stack.pop() else {
                        return Err("has an invalid binary expression".into());
                    };
                    let Some(left) = stack.pop() else {
                        return Err("has an invalid binary expression".into());
                    };
                    stack.push(
                        fold_declaration_binary(*operator, left, right).map_err(str::to_owned)?,
                    );
                }
                crate::ExprOp::BinaryRightFirst(expression) => {
                    let Some(right) = stack.pop() else {
                        return Err("has an invalid binary expression".into());
                    };
                    if right.as_integer() == 0 {
                        return Err(match expression.operation {
                            crate::BinaryOp::Div => "divides by zero",
                            crate::BinaryOp::Rem => "takes a remainder by zero",
                            _ => "has an invalid right-first binary operation",
                        }
                        .to_owned());
                    }
                    let Some(left) = self.fold_initializer_with_translation(
                        &expression.left,
                        visiting,
                        constants,
                        deferred.as_deref_mut(),
                        translation,
                        translate_all,
                    )?
                    else {
                        return Ok(None);
                    };
                    stack.push(
                        fold_declaration_binary(expression.operation, left, right)
                            .map_err(str::to_owned)?,
                    );
                }
                crate::ExprOp::LogicalAnd(right)
                | crate::ExprOp::LogicalOr(right)
                | crate::ExprOp::LogicalNand(right)
                | crate::ExprOp::LogicalNor(right) => {
                    let Some(left) = stack.pop() else {
                        return Err("has an invalid logical expression".into());
                    };
                    let value = match operation {
                        crate::ExprOp::LogicalAnd(_) if !left.truthy() => 0,
                        crate::ExprOp::LogicalOr(_) if left.truthy() => 1,
                        crate::ExprOp::LogicalNand(_) if !left.truthy() => 1,
                        crate::ExprOp::LogicalNor(_) if left.truthy() => 0,
                        _ => {
                            let Some(right) = self.fold_initializer_with_translation(
                                right,
                                visiting,
                                constants,
                                deferred.as_deref_mut(),
                                translation,
                                translate_all,
                            )?
                            else {
                                return Ok(None);
                            };
                            let truthy = right.truthy();
                            i64::from(
                                if matches!(
                                    operation,
                                    crate::ExprOp::LogicalNand(_) | crate::ExprOp::LogicalNor(_)
                                ) {
                                    !truthy
                                } else {
                                    truthy
                                },
                            )
                        }
                    };
                    stack.push(DeclarationValue::Integer(value));
                }
                crate::ExprOp::Ternary(expression) => {
                    let Some(condition) = stack.pop() else {
                        return Err("has an invalid ternary expression".into());
                    };
                    let Some(value) = self.fold_initializer_with_translation(
                        if condition.truthy() {
                            &expression.yes
                        } else {
                            &expression.no
                        },
                        visiting,
                        constants,
                        deferred.as_deref_mut(),
                        translation,
                        translate_all,
                    )?
                    else {
                        return Ok(None);
                    };
                    stack.push(value);
                }
                crate::ExprOp::TranslateAll { explicit_width } => {
                    let Some(value) = stack.pop() else {
                        return Err("has an invalid translation expression".into());
                    };
                    if *explicit_width {
                        return Ok(None);
                    }
                    let value = if translate_all {
                        let Some(value) = self.fold_translate_form(value, translation) else {
                            return Ok(None);
                        };
                        value
                    } else {
                        value
                    };
                    stack.push(value);
                }
                crate::ExprOp::Builtin(expression) => {
                    let mut values = Vec::with_capacity(expression.arguments.len());
                    for argument in &expression.arguments {
                        let Some(value) = self.fold_initializer_with_translation(
                            argument,
                            visiting,
                            constants,
                            deferred.as_deref_mut(),
                            translation,
                            translate_all
                                || matches!(
                                    expression.builtin,
                                    crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU
                                ),
                        )?
                        else {
                            return Ok(None);
                        };
                        values.push(match value {
                            DeclarationValue::Integer(value) => crate::Value::Int(value),
                            DeclarationValue::String(value) => crate::Value::string(value),
                        });
                    }
                    self.validate_initializer_builtin_values(expression.builtin, &values)?;
                    let value = self
                        .fold_initializer_context_builtin(expression.builtin, &values)?
                        .map_or_else(
                            || {
                                crate::evaluate_pure_builtin(expression.builtin, &values)
                                    .map_err(|error| error.message)
                            },
                            |value| Ok(Some(value)),
                        )?;
                    let Some(value) = value else {
                        return Ok(None);
                    };
                    if expression.builtin == crate::builtin_id::TR_NAME {
                        translation.last_ret = None;
                    }
                    stack.push(match value {
                        crate::Value::Int(value) => DeclarationValue::Integer(value),
                        crate::Value::Text(value) => DeclarationValue::String(value),
                        crate::Value::Empty => {
                            return Err("evaluates to an empty runtime value".into());
                        }
                    });
                }
                crate::ExprOp::GetNum(expression) => {
                    let Some(key) = self.fold_initializer_with_translation(
                        &expression.key,
                        visiting,
                        constants,
                        deferred.as_deref_mut(),
                        translation,
                        translate_all,
                    )?
                    else {
                        return Ok(None);
                    };
                    let dimension = match &expression.dimension {
                        Some(dimension) => {
                            let Some(value) = self.fold_initializer_with_translation(
                                dimension,
                                visiting,
                                constants,
                                deferred.as_deref_mut(),
                                translation,
                                translate_all,
                            )?
                            else {
                                return Ok(None);
                            };
                            let value = value.as_integer();
                            if value < 1 {
                                return Err("uses a GETNUM dimension below 1".into());
                            }
                            usize::try_from(value - 1)
                                .map_err(|_| "uses an invalid GETNUM dimension")?
                        }
                        None => 0,
                    };
                    let character = self.variables.get(expression.variable).is_some_and(|name| {
                        self.declaration_layouts.get(name).map_or_else(
                            || {
                                (self.project_config.runtime_flag("IgnoreCase")
                                    || name == name.to_uppercase())
                                    && crate::variable(name).is_some_and(|spec| spec.character)
                            },
                            |layout| layout.character,
                        )
                    });
                    let dimension = dimension + usize::from(character);
                    let key = key.as_era_string();
                    let Some(key) = key.as_str() else {
                        return Ok(None);
                    };
                    let value = self
                        .resolved_index_names
                        .get(&(expression.variable, dimension))
                        .and_then(|entries| entries.get(key))
                        .copied()
                        .or_else(|| {
                            (dimension == 1)
                                .then(|| {
                                    self.character_template_name_index(expression.variable, key)
                                })
                                .flatten()
                        })
                        .unwrap_or(-1);
                    stack.push(DeclarationValue::Integer(value));
                }
                _ => return Ok(None),
            }
        }
        if stack.len() != 1 {
            return Err("has an invalid expression stack".into());
        }
        Ok(stack.pop())
    }

    fn fold_translate_read(
        &self,
        value: DeclarationValue,
        translation: &mut FoldTranslation,
        enabled: bool,
    ) -> Option<DeclarationValue> {
        if !enabled {
            return Some(value);
        }
        let DeclarationValue::String(text) = value else {
            return Some(value);
        };
        let Some(original) = text.as_str() else {
            return Some(DeclarationValue::String(text));
        };
        let Some(value) = self.translations.lookup_exact("ALL", original) else {
            return Some(DeclarationValue::String(text));
        };
        if value.len() > MAX_FOLDED_STRING_BYTES {
            return None;
        }
        translation.last_ret = Some((value.len() <= 16 * 1024).then(|| value.to_owned()));
        Some(DeclarationValue::String(value.to_owned().into()))
    }

    fn fold_translate_form(
        &self,
        value: DeclarationValue,
        translation: &mut FoldTranslation,
    ) -> Option<DeclarationValue> {
        let text = value.as_era_string();
        let Some(original) = text.as_str() else {
            return self
                .translations
                .tables
                .is_empty()
                .then_some(DeclarationValue::String(text));
        };
        if let Some(value) = self.translations.lookup_exact("ALL", original) {
            if value.len() > MAX_FOLDED_STRING_BYTES {
                return None;
            }
            translation.last_ret = Some((value.len() <= 16 * 1024).then(|| value.to_owned()));
            return Some(DeclarationValue::String(value.to_owned().into()));
        }
        if original.len() > MAX_FOLDED_STRING_BYTES {
            return None;
        }
        if original.is_empty()
            || translation
                .last_ret
                .as_ref()
                .and_then(Option::as_deref)
                .is_some_and(|value| !value.is_empty() && original.contains(value))
        {
            return Some(DeclarationValue::String(text));
        }
        let mut work = original.len();
        let fallback = if self.translations.tables.contains_key("ALL") {
            let stripped = fold_translation_stripped(original)?;
            if stripped.is_empty() {
                original.to_owned()
            } else if let Some(value) = self.translations.lookup_exact("ALL", &stripped) {
                fold_translation_replace(original, &stripped, value, &mut work)?
            } else {
                original.to_owned()
            }
        } else {
            original.to_owned()
        };
        if fallback != original
            && self
                .translations
                .source_contexts
                .iter()
                .any(|source| crate::TranslationTable::context_suppresses_fallback(source.context))
        {
            return None;
        }
        for (table, entries) in &self.translations.tables {
            if table == "Palam" && self.translations.param_names {
                continue;
            }
            let mut seen = HashSet::new();
            for (key, value) in entries {
                work = work.checked_add(key.len().max(1))?;
                if work > MAX_CONSTANT_CACHE_BYTES {
                    return None;
                }
                if !seen.insert(key) {
                    continue;
                }
                let scratch = seen.len().checked_mul(std::mem::size_of::<&String>() * 4)?;
                if scratch.checked_add(work)? > MAX_CONSTANT_CACHE_BYTES {
                    return None;
                }
                work = work.checked_add(original.len())?;
                if work > MAX_CONSTANT_CACHE_BYTES {
                    return None;
                }
                if translation.last_ret.is_none()
                    && !value.is_empty()
                    && original.contains(value)
                    && fallback != original
                {
                    return None;
                }
                if !key.is_empty()
                    && original.contains(key)
                    && fold_translation_replace(original, key, value, &mut work)? != fallback
                {
                    return None;
                }
            }
        }
        Some(DeclarationValue::String(fallback.into()))
    }

    fn materialize_initializer_value(
        &self,
        variable: crate::VariableId,
        value: DeclarationValue,
        translate_all: bool,
    ) -> Option<crate::ExprOp> {
        match value {
            DeclarationValue::Integer(value) => Some(crate::ExprOp::Int(value)),
            DeclarationValue::String(value) => {
                if !translate_all
                    && self
                        .variables
                        .get(variable)
                        .is_some_and(|name| crate::project_name_table_alias(name).is_some())
                {
                    return None;
                }
                let Some(text) = value.as_str() else {
                    return Some(crate::ExprOp::Utf16String(
                        self.strings.id(&utf16_payload(&value)?)?,
                    ));
                };
                let id = self.strings.id(text)?;
                Some(if translate_all {
                    crate::ExprOp::LiteralString(id)
                } else {
                    crate::ExprOp::String(id)
                })
            }
        }
    }

    fn materialize_constant_index(
        &self,
        code: &crate::ExprCode,
        constants: &ConstantValues,
    ) -> Option<usize> {
        let DeclarationValue::Integer(index) =
            self.fold_dimension_initializer(code, constants).ok()??
        else {
            return None;
        };
        usize::try_from(index).ok()
    }

    #[expect(clippy::too_many_arguments)]
    fn materialize_forward_reads(
        &self,
        code: &mut crate::ExprCode,
        owner: crate::VariableId,
        constants: &ConstantValues,
        utf16_ids: &HashMap<ConstantKey, u32>,
        translate_all: bool,
        depth: usize,
        work: &mut usize,
    ) -> bool {
        if depth >= 128 {
            return false;
        }
        for operation in code {
            let Some(remaining) = work.checked_sub(1) else {
                return false;
            };
            *work = remaining;
            match operation {
                crate::ExprOp::Load(variable) if *variable >= owner => {
                    if let Some(&id) = utf16_ids.get(&(*variable, 0)) {
                        *operation = crate::ExprOp::Utf16String(id);
                        continue;
                    }
                    let Some(value) = self.declaration_constant_value(
                        *variable,
                        0,
                        &mut HashSet::new(),
                        constants,
                        false,
                        None,
                    ) else {
                        return false;
                    };
                    let Some(value) =
                        self.materialize_initializer_value(*variable, value, translate_all)
                    else {
                        return false;
                    };
                    *operation = value;
                }
                crate::ExprOp::LoadIndexed(indexed) if indexed.variable >= owner => {
                    let [index_code] = indexed.indices.as_slice() else {
                        return false;
                    };
                    let Some(index) = self.materialize_constant_index(index_code, constants) else {
                        return false;
                    };
                    let value = if let Some(&id) = utf16_ids.get(&(indexed.variable, index)) {
                        crate::ExprOp::Utf16String(id)
                    } else {
                        let Some(value) = self.declaration_constant_value(
                            indexed.variable,
                            index,
                            &mut HashSet::new(),
                            constants,
                            true,
                            None,
                        ) else {
                            return false;
                        };
                        let Some(value) = self.materialize_initializer_value(
                            indexed.variable,
                            value,
                            translate_all,
                        ) else {
                            return false;
                        };
                        value
                    };
                    if matches!(index_code.as_slice(), [crate::ExprOp::Int(_)]) {
                        *operation = value;
                        continue;
                    }
                    let mut condition = index_code.clone();
                    if !self.materialize_forward_reads(
                        &mut condition,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) {
                        return false;
                    }
                    let string = !matches!(value, crate::ExprOp::Int(_));
                    condition.push(crate::ExprOp::Ternary(Box::new(crate::TernaryExpr {
                        yes: smallvec::smallvec![value.clone()],
                        no: smallvec::smallvec![value],
                    })));
                    let (builtin, arguments) = if string {
                        (crate::builtin_id::SUBSTRINGU, vec![condition])
                    } else {
                        (
                            crate::builtin_id::LIMIT,
                            vec![
                                condition,
                                smallvec::smallvec![crate::ExprOp::Int(i64::MIN)],
                                smallvec::smallvec![crate::ExprOp::Int(i64::MAX)],
                            ],
                        )
                    };
                    *operation =
                        crate::ExprOp::Builtin(Box::new(crate::BuiltinExpr { builtin, arguments }));
                }
                crate::ExprOp::LoadIndexed(indexed) => {
                    for index in &mut indexed.indices {
                        if !self.materialize_forward_reads(
                            index,
                            owner,
                            constants,
                            utf16_ids,
                            translate_all,
                            depth + 1,
                            work,
                        ) {
                            return false;
                        }
                    }
                }
                crate::ExprOp::Builtin(builtin) => {
                    let all = translate_all
                        || matches!(
                            builtin.builtin,
                            crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU
                        );
                    for argument in &mut builtin.arguments {
                        if !self.materialize_forward_reads(
                            argument,
                            owner,
                            constants,
                            utf16_ids,
                            all,
                            depth + 1,
                            work,
                        ) {
                            return false;
                        }
                    }
                }
                crate::ExprOp::BinaryRightFirst(value) => {
                    if !self.materialize_forward_reads(
                        &mut value.left,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) {
                        return false;
                    }
                }
                crate::ExprOp::LogicalAnd(value)
                | crate::ExprOp::LogicalOr(value)
                | crate::ExprOp::LogicalNand(value)
                | crate::ExprOp::LogicalNor(value) => {
                    if !self.materialize_forward_reads(
                        value,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) {
                        return false;
                    }
                }
                crate::ExprOp::Ternary(value) => {
                    if !self.materialize_forward_reads(
                        &mut value.yes,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) || !self.materialize_forward_reads(
                        &mut value.no,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) {
                        return false;
                    }
                }
                crate::ExprOp::GetNum(value) => {
                    if !self.materialize_forward_reads(
                        &mut value.key,
                        owner,
                        constants,
                        utf16_ids,
                        translate_all,
                        depth + 1,
                        work,
                    ) || value.dimension.as_mut().is_some_and(|dimension| {
                        !self.materialize_forward_reads(
                            dimension,
                            owner,
                            constants,
                            utf16_ids,
                            translate_all,
                            depth + 1,
                            work,
                        )
                    }) {
                        return false;
                    }
                }
                crate::ExprOp::Int(_)
                | crate::ExprOp::String(_)
                | crate::ExprOp::LiteralString(_)
                | crate::ExprOp::Utf16String(_)
                | crate::ExprOp::Load(_)
                | crate::ExprOp::TranslateAll { .. }
                | crate::ExprOp::Unary(_)
                | crate::ExprOp::Binary(_) => {}
                _ => return false,
            }
        }
        true
    }

    pub(super) fn prepare_translation_initializer(
        &self,
        code: &crate::ExprCode,
        symbol: &str,
    ) -> Option<crate::ExprCode> {
        self.prepare_translation_initializer_with_constants(
            code,
            symbol,
            &ConstantValues::new(),
            &HashMap::new(),
        )
    }

    fn prepare_translation_initializer_with_constants(
        &self,
        code: &crate::ExprCode,
        symbol: &str,
        constants: &ConstantValues,
        utf16_ids: &HashMap<ConstantKey, u32>,
    ) -> Option<crate::ExprCode> {
        let owner = self.variables.id(symbol)?;
        let mut code = code.clone();
        let mut work = crate::MAX_COMPILE_INSTRUCTIONS;
        self.materialize_forward_reads(&mut code, owner, constants, utf16_ids, false, 0, &mut work)
            .then_some(code)
    }

    pub(super) fn initializer_translation_effectful(&self, code: &crate::ExprCode) -> bool {
        if !self.translations.has_name_tables() {
            return false;
        }
        let mut length = false;
        crate::visit_builtin_calls(code, &mut |builtin| {
            length |= matches!(
                builtin,
                crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU
            );
        });
        length
    }

    fn character_template_name_index(&self, variable: crate::VariableId, key: &str) -> Option<i64> {
        let variable = self.variables.get(variable)?;
        if !matches!(variable, "NAME" | "CALLNAME" | "RELATION") {
            return None;
        }
        const FIELDS: [&str; 4] = ["NAME", "CALLNAME", "NICKNAME", "MASTERNAME"];
        let mut lowest = None;
        for template in &self.character_templates {
            for field in FIELDS {
                let Some(value) = template.values.iter().rev().find(|value| {
                    value.indices.is_empty() && value.name.eq_ignore_ascii_case(field)
                }) else {
                    continue;
                };
                let Some(crate::InitialValue::String(value)) = value.value.as_ref() else {
                    continue;
                };
                if !value.is_empty() && value == key {
                    lowest =
                        Some(lowest.map_or(template.no, |current: i64| current.min(template.no)));
                }
            }
        }
        lowest
    }

    pub(super) fn fold_global_constants(&mut self, names: &[String]) {
        self.fold_constants(names, true);
    }

    pub(super) fn fold_local_constants(&mut self, names: &[String]) {
        self.fold_constants(names, false);
    }

    fn fold_constants(&mut self, names: &[String], report_errors: bool) {
        // Keep string interning in source order while resolving dependencies first.
        let (constants, cyclic) = self.resolve_global_constant_values(names, false);
        let mut utf16_ids = HashMap::new();
        let mut utf16_references = HashSet::new();
        for name in names {
            if let Some(layout) = self.declaration_layouts.get(name) {
                for code in &layout.initial_values {
                    if self.initializer_translation_effectful(code) {
                        crate::visit_variable_references(code, &mut |variable| {
                            utf16_references.insert(variable);
                        });
                    }
                }
            }
        }
        let mut utf16_bytes = constants.values().fold(0usize, |total, value| {
            let bytes = match value {
                DeclarationValue::Integer(_) => 0,
                DeclarationValue::String(crate::EraString::Utf8(value)) => value.len(),
                DeclarationValue::String(crate::EraString::Utf16(value)) => {
                    value.len().saturating_mul(2)
                }
            };
            total
                .saturating_add(bytes)
                .saturating_add(std::mem::size_of::<(ConstantKey, DeclarationValue)>() * 2)
        });
        for name in names {
            let Some(layout) = self.declaration_layouts.get(name) else {
                continue;
            };
            if layout.value_type != crate::ValueType::String {
                continue;
            }
            let values = layout.initial_values.clone();
            for (index, code) in values.iter().enumerate() {
                if let Ok(Some(DeclarationValue::String(value))) = self
                    .fold_declaration_initializer_inner(code, &mut HashSet::new(), &constants, None)
                {
                    if let Some(value) = value.as_str() {
                        self.strings.intern(value);
                    } else if !self
                        .variables
                        .id(name)
                        .is_some_and(|id| utf16_references.contains(&id))
                    {
                        continue;
                    } else if let Some(payload) = utf16_payload(&value) {
                        let id = if let Some(id) = self.strings.id(&payload) {
                            id
                        } else if let Some(total) = utf16_bytes.checked_add(payload.len())
                            && total <= MAX_CONSTANT_CACHE_BYTES
                        {
                            utf16_bytes = total;
                            self.strings.intern(payload)
                        } else {
                            self.diagnostics.push(crate::Diagnostic::error(
                                "E_DIM_INITIALIZER_EVALUATION",
                                format!("{name} initializer exceeds the constant memory limit"),
                                layout.initializer_span,
                            ));
                            continue;
                        };
                        if let Some(variable) = self.variables.id(name) {
                            utf16_ids.insert((variable, index), id);
                        }
                    } else {
                        self.diagnostics.push(crate::Diagnostic::error(
                            "E_DIM_INITIALIZER_EVALUATION",
                            format!("{name} initializer exceeds the constant memory limit"),
                            layout.initializer_span,
                        ));
                    }
                }
            }
        }
        for name in names {
            if self
                .variables
                .id(name)
                .is_some_and(|id| cyclic.contains(&id))
            {
                let span = self
                    .declaration_layouts
                    .get(name)
                    .map_or(crate::Span::default(), |layout| layout.initializer_span);
                self.diagnostics.push(crate::Diagnostic::error(
                    "E_DIM_INITIALIZER_EVALUATION",
                    format!("{name} initializer has a cyclic constant dependency"),
                    span,
                ));
            }
        }
        for _ in 0..names.len() {
            let mut changed = false;
            for name in names {
                let Some(values) = self
                    .declaration_layouts
                    .get(name)
                    .map(|layout| layout.initial_values.clone())
                else {
                    continue;
                };
                let folded = values
                    .iter()
                    .map(|code| {
                        let preserve = self.initializer_translation_effectful(code);
                        let prepared = preserve
                            .then(|| {
                                self.prepare_translation_initializer_with_constants(
                                    code, name, &constants, &utf16_ids,
                                )
                            })
                            .flatten();
                        match self.fold_declaration_initializer_inner(
                            code,
                            &mut HashSet::new(),
                            &constants,
                            None,
                        ) {
                            Ok(_) if prepared.is_some() => prepared.expect("checked initializer"),
                            Ok(None) if preserve => code.clone(),
                            Ok(Some(_)) if preserve => {
                                let span = self
                                    .declaration_layouts
                                    .get(name)
                                    .map_or(crate::Span::default(), |layout| layout.initializer_span);
                                self.diagnostics.push(crate::Diagnostic::error(
                                    "E_DIM_INITIALIZER_EVALUATION",
                                    format!("{name} initializer has translation effects that cannot be preserved"),
                                    span,
                                ));
                                code.clone()
                            }
                            Ok(Some(DeclarationValue::Integer(value))) => {
                                smallvec::smallvec![crate::ExprOp::Int(value)]
                            }
                            Ok(Some(DeclarationValue::String(value))) => {
                                if let Some(value) = value.as_str() {
                                    smallvec::smallvec![crate::ExprOp::String(
                                        self.strings.intern(value)
                                    )]
                                } else {
                                    self.inline_constant_loads(code, 0)
                                }
                            }
                            Ok(None) => self.inline_constant_loads(code, 0),
                            Err(message) => {
                                if !report_errors {
                                    return code.clone();
                                }
                                let span = self
                                    .declaration_layouts
                                    .get(name)
                                    .map_or(crate::Span::default(), |layout| {
                                        layout.initializer_span
                                    });
                                self.diagnostics.push(crate::Diagnostic::error(
                                    "E_DIM_INITIALIZER_EVALUATION",
                                    format!("{name} initializer {message}"),
                                    span,
                                ));
                                self.inline_constant_loads(code, 0)
                            }
                        }
                    })
                    .collect::<Vec<_>>();
                changed |= folded != values;
                if let Some(layout) = self.declaration_layouts.get_mut(name) {
                    layout.initial_values = folded;
                }
            }
            if !changed {
                break;
            }
        }
    }

    pub(super) fn fold_dimension_constants(&mut self, names: &[String]) {
        let (values, _) = self.resolve_global_constant_values(names, true);
        for name in names {
            let Some(variable) = self.variables.id(name) else {
                continue;
            };
            let Some(layout) = self.declaration_layouts.get_mut(name) else {
                continue;
            };
            for (index, code) in layout.initial_values.iter_mut().enumerate() {
                match values.get(&(variable, index)) {
                    Some(DeclarationValue::Integer(value)) => {
                        *code = smallvec::smallvec![crate::ExprOp::Int(*value)]
                    }
                    Some(DeclarationValue::String(value)) => {
                        if let Some(id) = value.as_str().and_then(|value| self.strings.id(value)) {
                            *code = smallvec::smallvec![crate::ExprOp::String(id)];
                        }
                    }
                    None => {}
                }
            }
        }
    }

    fn resolve_global_constant_values(
        &self,
        names: &[String],
        context_free: bool,
    ) -> (ConstantValues, HashSet<crate::VariableId>) {
        let ids = names
            .iter()
            .filter_map(|name| self.variables.id(name))
            .collect::<HashSet<_>>();
        let mut referenced = HashSet::new();
        for name in names {
            if let Some(layout) = self.declaration_layouts.get(name) {
                for code in &layout.initial_values {
                    crate::visit_variable_references(code, &mut |variable| {
                        if ids.contains(&variable) {
                            referenced.insert(variable);
                        }
                    });
                }
            }
        }
        if referenced.is_empty() {
            return (ConstantValues::new(), HashSet::new());
        }
        let mut constants = ConstantValues::new();
        let mut blocked = HashSet::new();
        let mut cyclic = HashSet::new();
        let mut retained = 0_usize;
        let mut work = crate::MAX_COMPILE_INSTRUCTIONS;
        for name in names {
            let (Some(variable), Some(layout)) =
                (self.variables.id(name), self.declaration_layouts.get(name))
            else {
                continue;
            };
            if !context_free && !referenced.contains(&variable) {
                continue;
            }
            for (offset, code) in layout.initial_values.iter().enumerate() {
                if matches!(
                    code.as_slice(),
                    [crate::ExprOp::Int(_)
                        | crate::ExprOp::String(_)
                        | crate::ExprOp::LiteralString(_)
                        | crate::ExprOp::Utf16String(_)]
                ) {
                    continue;
                }
                let root = (variable, offset);
                if constants.contains_key(&root) || blocked.contains(&root) {
                    continue;
                }
                let mut stack = vec![(root, false)];
                let mut active = HashSet::from([root]);
                while let Some(&(key, _)) = stack.last() {
                    let state_bytes = blocked
                        .len()
                        .saturating_add(stack.len())
                        .saturating_add(cyclic.len())
                        .saturating_mul(std::mem::size_of::<ConstantKey>() * 4);
                    if retained.saturating_add(state_bytes) > MAX_CONSTANT_CACHE_BYTES {
                        return (constants, cyclic);
                    }
                    let Some(code) = self
                        .variables
                        .get(key.0)
                        .and_then(|name| self.declaration_layouts.get(name))
                        .and_then(|layout| layout.initial_values.get(key.1))
                    else {
                        blocked.insert(key);
                        stack.pop();
                        active.remove(&key);
                        continue;
                    };
                    if matches!(
                        code.as_slice(),
                        [crate::ExprOp::Int(_)
                            | crate::ExprOp::String(_)
                            | crate::ExprOp::LiteralString(_)
                            | crate::ExprOp::Utf16String(_)]
                    ) {
                        stack.pop();
                        active.remove(&key);
                        continue;
                    }
                    let mut independent = true;
                    if context_free {
                        crate::visit_builtin_calls(code, &mut |_| independent = false);
                        crate::visit_function_calls(code, &mut |_| independent = false);
                        crate::visit_variable_references(code, &mut |variable| {
                            independent &= ids.contains(&variable);
                        });
                    }
                    if !independent {
                        blocked.insert(key);
                        stack.pop();
                        active.remove(&key);
                        continue;
                    }
                    let Some(cost) = constant_fold_cost(code, work) else {
                        return (constants, cyclic);
                    };
                    work -= cost;
                    let mut deferred = DeferredConstants {
                        eligible: &ids,
                        blocked: &blocked,
                        pending: None,
                    };
                    let value = self.fold_declaration_initializer_inner(
                        code,
                        &mut HashSet::new(),
                        &constants,
                        Some(&mut deferred),
                    );
                    let dependency = deferred.pending;
                    if let Ok(Some(value)) = value {
                        let bytes = match &value {
                            DeclarationValue::Integer(_) => 0,
                            DeclarationValue::String(crate::EraString::Utf8(value)) => value.len(),
                            DeclarationValue::String(crate::EraString::Utf16(value)) => {
                                value.len().saturating_mul(2)
                            }
                        };
                        let bytes = std::mem::size_of::<(ConstantKey, DeclarationValue)>()
                            .saturating_mul(2)
                            .saturating_add(bytes);
                        let Some(total) = retained.checked_add(bytes) else {
                            return (constants, cyclic);
                        };
                        if total.saturating_add(state_bytes) > MAX_CONSTANT_CACHE_BYTES {
                            return (constants, cyclic);
                        }
                        constants.insert(key, value);
                        retained = total;
                        stack.pop();
                        active.remove(&key);
                    } else if let Some((dependency, indexed)) = dependency {
                        if active.insert(dependency) {
                            stack.push((dependency, indexed));
                        } else {
                            let begin = stack
                                .iter()
                                .position(|(key, _)| *key == dependency)
                                .expect("active dependency is in the stack");
                            if indexed || stack[begin + 1..].iter().any(|(_, indexed)| *indexed) {
                                cyclic.extend(stack[begin..].iter().map(|(key, _)| key.0));
                            }
                            blocked.insert(key);
                            stack.pop();
                            active.remove(&key);
                        }
                    } else {
                        blocked.insert(key);
                        stack.pop();
                        active.remove(&key);
                    }
                }
            }
        }
        (constants, cyclic)
    }

    fn inline_constant_loads(&self, code: &crate::ExprCode, depth: usize) -> crate::ExprCode {
        if depth >= MAX_CONSTANT_FOLD_DEPTH {
            return code.clone();
        }
        let mut budget = crate::MAX_COMPILE_INSTRUCTIONS;
        self.inline_constant_loads_with_budget(
            code,
            depth,
            &mut budget,
            &mut std::collections::HashSet::new(),
        )
    }

    fn inline_constant_loads_with_budget(
        &self,
        code: &crate::ExprCode,
        depth: usize,
        budget: &mut usize,
        visiting: &mut std::collections::HashSet<(crate::VariableId, usize)>,
    ) -> crate::ExprCode {
        if depth >= MAX_CONSTANT_FOLD_DEPTH {
            return code.clone();
        }
        let mut expanded = crate::ExprCode::new();
        for operation in code {
            let replacement = match operation {
                crate::ExprOp::Load(variable) => self
                    .constant_code(*variable, 0)
                    .map(|code| ((*variable, 0), code)),
                crate::ExprOp::LoadIndexed(expression) => {
                    self.constant_index(expression).and_then(|index| {
                        self.constant_code(expression.variable, index)
                            .map(|code| ((expression.variable, index), code))
                    })
                }
                _ => None,
            };
            if let Some((key, code)) = replacement
                && code.len() <= *budget
                && visiting.insert(key)
            {
                *budget -= code.len();
                expanded.extend(self.inline_constant_loads_with_budget(
                    &code,
                    depth + 1,
                    budget,
                    visiting,
                ));
                visiting.remove(&key);
            } else {
                expanded
                    .push(self.inline_nested_constant_loads(operation, depth, budget, visiting));
            }
        }
        expanded
    }

    fn inline_nested_constant_loads(
        &self,
        operation: &crate::ExprOp,
        depth: usize,
        budget: &mut usize,
        visiting: &mut std::collections::HashSet<(crate::VariableId, usize)>,
    ) -> crate::ExprOp {
        match operation {
            crate::ExprOp::LoadIndexed(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.indices = expression
                    .indices
                    .iter()
                    .map(|index| {
                        self.inline_constant_loads_with_budget(index, depth, budget, visiting)
                    })
                    .collect();
                crate::ExprOp::LoadIndexed(Box::new(expression))
            }
            crate::ExprOp::Builtin(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.arguments = expression
                    .arguments
                    .iter()
                    .map(|argument| {
                        self.inline_constant_loads_with_budget(argument, depth, budget, visiting)
                    })
                    .collect();
                crate::ExprOp::Builtin(Box::new(expression))
            }
            crate::ExprOp::GetNum(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.key = self.inline_constant_loads_with_budget(
                    &expression.key,
                    depth,
                    budget,
                    visiting,
                );
                expression.dimension = expression.dimension.as_ref().map(|dimension| {
                    self.inline_constant_loads_with_budget(dimension, depth, budget, visiting)
                });
                crate::ExprOp::GetNum(Box::new(expression))
            }
            crate::ExprOp::Format(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.value = self.inline_constant_loads_with_budget(
                    &expression.value,
                    depth,
                    budget,
                    visiting,
                );
                expression.width = self.inline_constant_loads_with_budget(
                    &expression.width,
                    depth,
                    budget,
                    visiting,
                );
                crate::ExprOp::Format(Box::new(expression))
            }
            crate::ExprOp::LogicalAnd(value) => crate::ExprOp::LogicalAnd(Box::new(
                self.inline_constant_loads_with_budget(value, depth, budget, visiting),
            )),
            crate::ExprOp::LogicalOr(value) => crate::ExprOp::LogicalOr(Box::new(
                self.inline_constant_loads_with_budget(value, depth, budget, visiting),
            )),
            crate::ExprOp::LogicalNand(value) => crate::ExprOp::LogicalNand(Box::new(
                self.inline_constant_loads_with_budget(value, depth, budget, visiting),
            )),
            crate::ExprOp::LogicalNor(value) => crate::ExprOp::LogicalNor(Box::new(
                self.inline_constant_loads_with_budget(value, depth, budget, visiting),
            )),
            crate::ExprOp::Ternary(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.yes = self.inline_constant_loads_with_budget(
                    &expression.yes,
                    depth,
                    budget,
                    visiting,
                );
                expression.no =
                    self.inline_constant_loads_with_budget(&expression.no, depth, budget, visiting);
                crate::ExprOp::Ternary(Box::new(expression))
            }
            crate::ExprOp::BinaryRightFirst(expression) => {
                let mut expression = expression.as_ref().clone();
                expression.left = self.inline_constant_loads_with_budget(
                    &expression.left,
                    depth,
                    budget,
                    visiting,
                );
                crate::ExprOp::BinaryRightFirst(Box::new(expression))
            }
            _ => operation.clone(),
        }
    }

    fn constant_code(&self, variable: crate::VariableId, index: usize) -> Option<crate::ExprCode> {
        let name = self.variables.get(variable)?;
        let layout = self.declaration_layouts.get(name)?;
        if !layout.constant {
            return None;
        }
        Some(layout.initial_values.get(index)?.clone())
    }

    fn constant_index(&self, expression: &crate::IndexedExpr) -> Option<usize> {
        let name = self.variables.get(expression.variable)?;
        let dimensions = &self.declaration_layouts.get(name)?.dimensions;
        if expression.indices.len() > dimensions.len() {
            return None;
        }
        let mut flat = 0_usize;
        for (offset, dimension) in dimensions.iter().enumerate() {
            let index = expression
                .indices
                .get(offset)
                .map(|index| {
                    self.fold_declaration_initializer(index)
                        .ok()
                        .flatten()
                        .map(|value| value.as_integer())
                })
                .unwrap_or(Some(0))?;
            let index = usize::try_from(index).ok()?;
            if index >= *dimension as usize {
                return None;
            }
            flat = flat.checked_mul(*dimension as usize)?.checked_add(index)?;
        }
        Some(flat)
    }

    fn fold_initializer_varsize(
        &self,
        arguments: &[crate::Value],
    ) -> Result<Option<crate::Value>, String> {
        if !(1..=2).contains(&arguments.len()) {
            return Err(format!(
                "VARSIZE expects 1..=2 arguments, got {}",
                arguments.len()
            ));
        }
        let name = match &arguments[0] {
            crate::Value::Int(value) => value.to_string(),
            crate::Value::Text(value) => {
                let Some(value) = value.as_str() else {
                    return Ok(None);
                };
                value.to_owned()
            }
            crate::Value::Empty => String::new(),
        };
        if name.trim() != name {
            return Err(format!("VARSIZE variable does not exist: {name}"));
        }
        let name = self.variable_name_key(&name);
        let standard = (self.project_config.runtime_flag("IgnoreCase")
            || name == name.to_uppercase())
        .then(|| crate::variable(&name))
        .flatten();
        if !self.declaration_layouts.contains_key(&name) && standard.is_none() {
            return Err(format!("VARSIZE variable does not exist: {name}"));
        }
        if self
            .declaration_layouts
            .get(&name)
            .is_some_and(|layout| layout.forbidden)
        {
            return Err(format!("VARSIZE variable is prohibited: {name}"));
        }
        let mut dimension = i64::from(arguments.get(1).map_or(0, crate::Value::as_int) as i32);
        if dimension < 0 {
            return Err("VARSIZE dimension cannot be negative".into());
        }
        if self.project_config.varsize_erd && dimension > 0 {
            dimension -= 1;
        }
        let is_random = self.declaration_layouts.get(&name).map_or_else(
            || {
                (self.project_config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
                    && crate::variable(&name)
                        .is_some_and(|spec| spec.computed == crate::ComputedVariable::Random)
            },
            |layout| layout.computed == crate::ComputedVariable::Random,
        );
        if is_random {
            return Err("VARSIZE cannot query the RAND pseudo variable".into());
        }
        let dimensions = self
            .declaration_layouts
            .get(&name)
            .map(|layout| layout.dimensions.as_slice())
            .or_else(|| {
                (self.project_config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
                    .then(|| crate::variable(&name))
                    .flatten()
                    .map(|spec| spec.dimensions)
            })
            .ok_or_else(|| format!("VARSIZE variable does not exist: {name}"))?;
        let size = dimensions
            .get(dimension as usize)
            .copied()
            .ok_or_else(|| format!("VARSIZE dimension {dimension} is invalid for {name}"))?;
        Ok(Some(crate::Value::Int(i64::from(size))))
    }

    fn fold_initializer_context_builtin(
        &self,
        builtin: u32,
        arguments: &[crate::Value],
    ) -> Result<Option<crate::Value>, String> {
        let color = match builtin {
            crate::builtin_id::GETDEFCOLOR => Some(self.project_config.foreground_color),
            crate::builtin_id::GETDEFBGCOLOR => Some(self.project_config.background_color),
            crate::builtin_id::GETFOCUSCOLOR => Some(self.project_config.focus_color),
            crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU => {
                if arguments.len() != 1 {
                    return Err("string length expects one argument".into());
                }
                let value = arguments[0].as_era_string();
                return Ok(Some(crate::Value::Int(
                    if builtin == crate::builtin_id::STRLENSU {
                        value.utf16_len() as i64
                    } else {
                        crate::encoding::encoded_length(
                            &value,
                            self.project_config.east_asian_language,
                        )
                    },
                )));
            }
            crate::builtin_id::TR_NAME => {
                if arguments.iter().any(|argument| {
                    matches!(argument, crate::Value::Text(value) if value.as_str().is_none())
                }) {
                    return Ok(None);
                }
                return self
                    .fold_translation_name(arguments)
                    .map(|value| Some(crate::Value::string(value)));
            }
            crate::builtin_id::VARSIZE => return self.fold_initializer_varsize(arguments),
            _ => None,
        };
        let Some(color) = color else {
            return Ok(None);
        };
        if !arguments.is_empty() {
            return Err("color getter expects no arguments".into());
        }
        Ok(Some(crate::Value::Int(i64::from(color))))
    }

    fn declaration_constant_value(
        &self,
        variable: crate::VariableId,
        index: usize,
        visiting: &mut HashSet<ConstantKey>,
        constants: &ConstantValues,
        indexed: bool,
        deferred: Option<&mut DeferredConstants<'_>>,
    ) -> Option<DeclarationValue> {
        if let Some(value) = constants.get(&(variable, index)) {
            return Some(value.clone());
        }
        let name = self.variables.get(variable)?;
        let code = self
            .declaration_layouts
            .get(name)?
            .initial_values
            .get(index)?;
        match code.as_slice() {
            [crate::ExprOp::Int(value)] => Some(DeclarationValue::Integer(*value)),
            [crate::ExprOp::String(value) | crate::ExprOp::LiteralString(value)] => Some(
                DeclarationValue::String(self.strings.get(*value)?.to_owned().into()),
            ),
            [crate::ExprOp::Utf16String(value)] => {
                Some(DeclarationValue::String(crate::EraString::from_utf16(
                    crate::__internal::utf16_string_units(self.strings.get(*value)?)?,
                )))
            }
            _ => {
                if let Some(deferred) = deferred {
                    if deferred.eligible.contains(&variable) {
                        let key = (variable, index);
                        if !deferred.blocked.contains(&key) {
                            deferred.pending = Some((key, indexed));
                        }
                        return None;
                    }
                    return self
                        .fold_declaration_initializer_inner(
                            code,
                            visiting,
                            constants,
                            Some(deferred),
                        )
                        .ok()
                        .flatten();
                }
                self.fold_declaration_initializer_inner(code, visiting, constants, None)
                    .ok()
                    .flatten()
            }
        }
    }

    fn initializer_context_builtin_is_constant(
        &self,
        builtin: u32,
        arguments: &[crate::ExprCode],
    ) -> bool {
        if matches!(
            builtin,
            crate::builtin_id::GETDEFCOLOR
                | crate::builtin_id::GETDEFBGCOLOR
                | crate::builtin_id::GETFOCUSCOLOR
        ) {
            return arguments.is_empty();
        }
        if matches!(
            builtin,
            crate::builtin_id::STRLENS | crate::builtin_id::STRLENSU
        ) {
            return arguments.len() == 1;
        }
        if builtin == crate::builtin_id::TR_NAME {
            return arguments.len() == 2;
        }
        if builtin != crate::builtin_id::VARSIZE {
            return false;
        }
        let Some(name) = arguments.first().and_then(|argument| {
            self.fold_declaration_initializer(argument)
                .ok()
                .flatten()
                .map(|value| value.as_era_string())
        }) else {
            return false;
        };
        let name = self.variable_name_key(&name.to_string_lossy());
        if let Some(layout) = self.declaration_layouts.get(&name) {
            return !layout.reference && layout.computed != crate::ComputedVariable::Random;
        }
        (self.project_config.runtime_flag("IgnoreCase") || name == name.to_uppercase())
            .then(|| crate::variable(&name))
            .flatten()
            .is_some_and(|spec| !spec.reference && spec.computed != crate::ComputedVariable::Random)
    }

    fn fold_translation_name(&self, arguments: &[crate::Value]) -> Result<String, String> {
        let [crate::Value::Text(table), key] = arguments else {
            return Err("TR_NAME requires a string table name and key".into());
        };
        let table_name = table.to_string_lossy();
        let Some((translation_table, table_spec)) = crate::project_name_table_alias(&table_name)
        else {
            return Err("TR_NAME table does not exist".into());
        };
        let Some(target) = table_spec.targets.first() else {
            return Err("TR_NAME table has no index target".into());
        };
        let variable_name = self.project_config.variable_name_key(target.variable);
        let names = table_spec
            .name_variable
            .map(|name| self.initializer_translation_names(name))
            .unwrap_or_default();
        let mut entries = self.index_names.iter().filter(|entry| {
            self.project_config.variable_name_key(&entry.variable) == variable_name
                && entry.dimension == target.dimension
        });
        let original = match key {
            crate::Value::Text(key) => {
                let key = key.to_string_lossy();
                if !key.is_empty() && !names.is_empty() {
                    names
                        .values()
                        .find(|name| name.as_str() == key.as_str())
                        .map(String::as_str)
                } else if !key.is_empty() {
                    entries
                        .find(|entry| entry.name == key)
                        .map(|entry| entry.name.as_str())
                } else {
                    None
                }
            }
            crate::Value::Int(index) => {
                if !names.is_empty() {
                    names.get(index).and_then(|name| {
                        (!name.is_empty()
                            && !names.range(..*index).any(|(_, earlier)| earlier == name))
                        .then_some(name.as_str())
                    })
                } else {
                    entries
                        .find(|entry| entry.index == *index && !entry.name.is_empty())
                        .map(|entry| entry.name.as_str())
                }
            }
            crate::Value::Empty => None,
        }
        .ok_or_else(|| "TR_NAME source name or index does not exist".to_owned())?;
        Ok(self
            .translations
            .lookup_exact(translation_table.name(), original)
            .unwrap_or(original)
            .to_owned())
    }

    fn initializer_translation_names(
        &self,
        variable: &str,
    ) -> std::collections::BTreeMap<i64, String> {
        let variable = self.project_config.variable_name_key(variable);
        let mut names = std::collections::BTreeMap::new();
        if let Some(layout) = self.declaration_layouts.get(&variable) {
            for (index, code) in layout.initial_values.iter().enumerate() {
                if let [crate::ExprOp::String(id) | crate::ExprOp::LiteralString(id)] =
                    code.as_slice()
                    && let Some(name) = self.strings.get(*id)
                    && !name.is_empty()
                {
                    names.insert(index as i64, name.to_owned());
                }
            }
        }
        for initial in &self.initial_variables {
            let [index] = initial.indices.as_slice() else {
                continue;
            };
            if self.project_config.variable_name_key(&initial.name) == variable
                && let Some(crate::InitialValue::String(name)) = &initial.value
            {
                if name.is_empty() {
                    names.remove(index);
                } else {
                    names.insert(*index, name.clone());
                }
            }
        }
        names
    }
}
