use super::{Compiler, Diagnostic, ExprCompiler, initializer::ConstantValues};
use crate::NameMap;
use std::collections::{HashSet, VecDeque};

pub(super) const MAX_FOLDED_STRING_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum DeclarationValue {
    Integer(i64),
    String(crate::EraString),
}

impl DeclarationValue {
    pub(super) fn as_integer(&self) -> i64 {
        match self {
            Self::Integer(value) => *value,
            Self::String(value) => value.to_string_lossy().trim().parse().unwrap_or(0),
        }
    }

    pub(super) fn as_era_string(&self) -> crate::EraString {
        match self {
            Self::Integer(value) => value.to_string().into(),
            Self::String(value) => value.clone(),
        }
    }

    pub(super) fn truthy(&self) -> bool {
        match self {
            Self::Integer(value) => *value != 0,
            Self::String(value) => !value.is_empty(),
        }
    }
}

pub(super) fn fold_binary(
    operator: crate::BinaryOp,
    left: DeclarationValue,
    right: DeclarationValue,
) -> Result<DeclarationValue, &'static str> {
    use crate::BinaryOp;

    let valid_operands = match operator {
        BinaryOp::Add => matches!(
            (&left, &right),
            (DeclarationValue::Integer(_), DeclarationValue::Integer(_))
                | (DeclarationValue::String(_), DeclarationValue::String(_))
        ),
        BinaryOp::Mul => matches!(
            (&left, &right),
            (DeclarationValue::Integer(_), DeclarationValue::Integer(_))
                | (DeclarationValue::String(_), DeclarationValue::Integer(_))
                | (DeclarationValue::Integer(_), DeclarationValue::String(_))
        ),
        BinaryOp::Equal
        | BinaryOp::NotEqual
        | BinaryOp::Less
        | BinaryOp::LessEqual
        | BinaryOp::Greater
        | BinaryOp::GreaterEqual => matches!(
            (&left, &right),
            (DeclarationValue::Integer(_), DeclarationValue::Integer(_))
                | (DeclarationValue::String(_), DeclarationValue::String(_))
        ),
        _ => matches!(
            (&left, &right),
            (DeclarationValue::Integer(_), DeclarationValue::Integer(_))
        ),
    };
    if !valid_operands {
        return Err("binary operator operands have incompatible types");
    }

    let boolean = |value| DeclarationValue::Integer(i64::from(value));
    Ok(match operator {
        BinaryOp::Add
            if matches!(left, DeclarationValue::String(_))
                || matches!(right, DeclarationValue::String(_)) =>
        {
            DeclarationValue::String(fold_string_concat(left, right)?)
        }
        BinaryOp::Add => {
            DeclarationValue::Integer(left.as_integer().wrapping_add(right.as_integer()))
        }
        BinaryOp::Sub => {
            DeclarationValue::Integer(left.as_integer().wrapping_sub(right.as_integer()))
        }
        BinaryOp::Mul
            if matches!(left, DeclarationValue::String(_))
                || matches!(right, DeclarationValue::String(_)) =>
        {
            let (text, count) = match (left, right) {
                (DeclarationValue::String(text), count) => (text, count.as_integer()),
                (count, DeclarationValue::String(text)) => (text, count.as_integer()),
                _ => unreachable!("string multiplication requires a string operand"),
            };
            if !(0..10_000).contains(&count) {
                return Err("string repetition count must be in 0..10000");
            }
            DeclarationValue::String(fold_string_repeat(text, count as usize)?)
        }
        BinaryOp::Mul => {
            DeclarationValue::Integer(left.as_integer().wrapping_mul(right.as_integer()))
        }
        BinaryOp::Div if right.as_integer() == 0 => return Err("divides by zero"),
        BinaryOp::Div if left.as_integer() == i64::MIN && right.as_integer() == -1 => {
            return Err("signed integer division overflow");
        }
        BinaryOp::Div => DeclarationValue::Integer(left.as_integer() / right.as_integer()),
        BinaryOp::Rem if right.as_integer() == 0 => return Err("takes a remainder by zero"),
        BinaryOp::Rem if left.as_integer() == i64::MIN && right.as_integer() == -1 => {
            return Err("signed integer remainder overflow");
        }
        BinaryOp::Rem => DeclarationValue::Integer(left.as_integer() % right.as_integer()),
        BinaryOp::Equal => boolean(left == right),
        BinaryOp::NotEqual => boolean(left != right),
        BinaryOp::Less if string_pair(&left, &right) => boolean(
            left.as_era_string()
                .cmp_utf16(&right.as_era_string())
                .is_lt(),
        ),
        BinaryOp::Less => boolean(left.as_integer() < right.as_integer()),
        BinaryOp::LessEqual if string_pair(&left, &right) => boolean(
            left.as_era_string()
                .cmp_utf16(&right.as_era_string())
                .is_le(),
        ),
        BinaryOp::LessEqual => boolean(left.as_integer() <= right.as_integer()),
        BinaryOp::Greater if string_pair(&left, &right) => boolean(
            left.as_era_string()
                .cmp_utf16(&right.as_era_string())
                .is_gt(),
        ),
        BinaryOp::Greater => boolean(left.as_integer() > right.as_integer()),
        BinaryOp::GreaterEqual if string_pair(&left, &right) => boolean(
            left.as_era_string()
                .cmp_utf16(&right.as_era_string())
                .is_ge(),
        ),
        BinaryOp::GreaterEqual => boolean(left.as_integer() >= right.as_integer()),
        BinaryOp::BitAnd => DeclarationValue::Integer(left.as_integer() & right.as_integer()),
        BinaryOp::BitOr => DeclarationValue::Integer(left.as_integer() | right.as_integer()),
        BinaryOp::BitXor => DeclarationValue::Integer(left.as_integer() ^ right.as_integer()),
        BinaryOp::ShiftLeft => DeclarationValue::Integer(
            left.as_integer()
                .wrapping_shl((right.as_integer() & 63) as u32),
        ),
        BinaryOp::ShiftRight => DeclarationValue::Integer(
            left.as_integer()
                .wrapping_shr((right.as_integer() & 63) as u32),
        ),
        BinaryOp::LogicalAnd => boolean(left.truthy() && right.truthy()),
        BinaryOp::LogicalOr => boolean(left.truthy() || right.truthy()),
        BinaryOp::LogicalXor => boolean(left.truthy() != right.truthy()),
        BinaryOp::LogicalNand => boolean(!(left.truthy() && right.truthy())),
        BinaryOp::LogicalNor => boolean(!(left.truthy() || right.truthy())),
    })
}

fn fold_string_concat(
    left: DeclarationValue,
    right: DeclarationValue,
) -> Result<crate::EraString, &'static str> {
    let left = left.as_era_string();
    let right = right.as_era_string();
    let length = if matches!(
        (&left, &right),
        (crate::EraString::Utf16(_), _) | (_, crate::EraString::Utf16(_))
    ) {
        left.utf16_len()
            .checked_add(right.utf16_len())
            .and_then(|length| length.checked_mul(2))
    } else {
        folded_string_bytes(&left).checked_add(folded_string_bytes(&right))
    };
    if length.is_none_or(|length| length > MAX_FOLDED_STRING_BYTES) {
        return Err("constant string exceeds 16 MiB");
    }
    match (&left, &right) {
        (crate::EraString::Utf8(left), crate::EraString::Utf8(right)) => {
            let mut output = String::new();
            output
                .try_reserve_exact(left.len() + right.len())
                .map_err(|_| "cannot allocate folded string")?;
            output.push_str(left);
            output.push_str(right);
            Ok(output.into())
        }
        _ => {
            let mut output = Vec::new();
            output
                .try_reserve_exact(left.utf16_len() + right.utf16_len())
                .map_err(|_| "cannot allocate folded string")?;
            output.extend(left.to_utf16());
            output.extend(right.to_utf16());
            Ok(crate::EraString::from_utf16(output))
        }
    }
}

fn fold_string_repeat(
    text: crate::EraString,
    count: usize,
) -> Result<crate::EraString, &'static str> {
    let length = folded_string_bytes(&text)
        .checked_mul(count)
        .filter(|length| *length <= MAX_FOLDED_STRING_BYTES)
        .ok_or("constant string exceeds 16 MiB")?;
    match text {
        crate::EraString::Utf8(text) => {
            let mut output = String::new();
            output
                .try_reserve_exact(length)
                .map_err(|_| "cannot allocate folded string")?;
            for _ in 0..count {
                output.push_str(&text);
            }
            Ok(output.into())
        }
        crate::EraString::Utf16(text) => {
            let mut output = Vec::new();
            output
                .try_reserve_exact(text.len().saturating_mul(count))
                .map_err(|_| "cannot allocate folded string")?;
            for _ in 0..count {
                output.extend(&text);
            }
            Ok(crate::EraString::from_utf16(output))
        }
    }
}

fn folded_string_bytes(value: &crate::EraString) -> usize {
    match value {
        crate::EraString::Utf8(value) => value.len(),
        crate::EraString::Utf16(value) => value.len().saturating_mul(2),
    }
}

fn string_pair(left: &DeclarationValue, right: &DeclarationValue) -> bool {
    matches!(
        (left, right),
        (DeclarationValue::String(_), DeclarationValue::String(_))
    )
}

impl Compiler {
    pub(super) fn cyclic_dimension_nodes(dependents: &[Vec<usize>]) -> Vec<bool> {
        let mut indegree = vec![0_usize; dependents.len()];
        for dependencies in dependents {
            for &dependent in dependencies {
                indegree[dependent] += 1;
            }
        }
        let mut ready = VecDeque::from_iter(
            indegree
                .iter()
                .enumerate()
                .filter_map(|(index, &degree)| (degree == 0).then_some(index)),
        );
        let mut removed = vec![false; dependents.len()];
        while let Some(index) = ready.pop_front() {
            removed[index] = true;
            for &dependent in &dependents[index] {
                indegree[dependent] -= 1;
                if indegree[dependent] == 0 {
                    ready.push_back(dependent);
                }
            }
        }
        removed.into_iter().map(|value| !value).collect()
    }

    pub(super) fn compile_dimension_expression(
        &mut self,
        expression: &str,
        aliases: Option<&NameMap<String, u32>>,
        span: crate::Span,
    ) -> Result<crate::ExprCode, Diagnostic> {
        self.compile_dimension_expression_inner(expression, aliases, span, true)
    }

    pub(super) fn compile_dimension_expression_inner(
        &mut self,
        expression: &str,
        aliases: Option<&NameMap<String, u32>>,
        span: crate::Span,
        rewrite_aliases: bool,
    ) -> Result<crate::ExprCode, Diagnostic> {
        let binding = self.expr_binding_options();
        let declaration_layouts = &self.declaration_layouts;
        let start = self.variables.len();
        let mut code = ExprCompiler::compile_named_with_options(
            expression,
            &mut self.variables,
            &mut self.strings,
            aliases,
            Some(&self.expression_functions),
            Some(&self.resolved_index_names),
            Some(declaration_layouts),
            binding,
            span,
        )?;
        self.register_qualified_local_layouts(start, aliases);
        if rewrite_aliases && let Some(aliases) = aliases {
            self.rewrite_initializer_aliases(&mut code, aliases, true);
        }
        Ok(code)
    }

    pub(super) fn dimension_dependency_names(
        &self,
        code: &crate::ExprCode,
        constants: &ConstantValues,
    ) -> HashSet<String> {
        fn nested(
            compiler: &Compiler,
            code: &crate::ExprCode,
            constants: &ConstantValues,
            names: &mut HashSet<String>,
        ) {
            for operation in code {
                match operation {
                    crate::ExprOp::Builtin(expression) => {
                        if expression.builtin == crate::builtin_id::VARSIZE
                            && let Some(argument) = expression.arguments.first()
                            && let Some(name) = compiler
                                .fold_dimension_initializer(argument, constants)
                                .ok()
                                .flatten()
                                .map(|value| value.as_era_string().to_string_lossy())
                        {
                            names.insert(name);
                        }
                        for argument in &expression.arguments {
                            nested(compiler, argument, constants, names);
                        }
                    }
                    crate::ExprOp::LoadIndexed(expression) => {
                        for index in &expression.indices {
                            nested(compiler, index, constants, names);
                        }
                    }
                    crate::ExprOp::BinaryRightFirst(expression) => {
                        nested(compiler, &expression.left, constants, names);
                    }
                    crate::ExprOp::GetNum(expression) => {
                        nested(compiler, &expression.key, constants, names);
                        if let Some(dimension) = &expression.dimension {
                            nested(compiler, dimension, constants, names);
                        }
                    }
                    crate::ExprOp::Format(expression) => {
                        nested(compiler, &expression.value, constants, names);
                        nested(compiler, &expression.width, constants, names);
                    }
                    crate::ExprOp::LogicalAnd(value)
                    | crate::ExprOp::LogicalOr(value)
                    | crate::ExprOp::LogicalNand(value)
                    | crate::ExprOp::LogicalNor(value) => nested(compiler, value, constants, names),
                    crate::ExprOp::Ternary(expression) => {
                        nested(compiler, &expression.yes, constants, names);
                        nested(compiler, &expression.no, constants, names);
                    }
                    _ => {}
                }
            }
        }

        let mut names = HashSet::new();
        crate::visit_variable_references(code, &mut |variable| {
            if let Some(name) = self.variables.get(variable) {
                names.insert(name.to_owned());
            }
        });
        nested(self, code, constants, &mut names);
        names
    }

    pub(super) fn constant_initializer_dependencies(
        &self,
        symbol: &str,
        constants: &ConstantValues,
    ) -> HashSet<String> {
        let Some(layout) = self
            .declaration_layouts
            .get(symbol)
            .filter(|layout| layout.constant)
        else {
            return HashSet::new();
        };
        layout
            .initial_values
            .iter()
            .flat_map(|code| self.dimension_dependency_names(code, constants))
            .collect()
    }

    pub(super) fn insert_dimension_dependency(
        dependents: &mut [Vec<usize>],
        dependency: usize,
        dependent: usize,
    ) -> bool {
        match dependents[dependency].binary_search(&dependent) {
            Ok(_) => false,
            Err(index) => {
                dependents[dependency].insert(index, dependent);
                true
            }
        }
    }

    pub(super) fn queue_dimension_dependents(
        index: usize,
        dependents: &[Vec<usize>],
        constants: &[bool],
        queued: &mut [bool],
        pending: &mut VecDeque<usize>,
    ) {
        let mut visited = HashSet::new();
        let mut walk = vec![index];
        while let Some(index) = walk.pop() {
            if !visited.insert(index) {
                continue;
            }
            for &dependent in &dependents[index] {
                if !queued[dependent] {
                    queued[dependent] = true;
                    pending.push_back(dependent);
                }
                if constants[dependent] {
                    walk.push(dependent);
                }
            }
        }
    }

    pub(super) fn compile_dimension_dependencies(
        &mut self,
        declaration: &crate::hir::HirDeclaration,
        aliases: Option<&NameMap<String, u32>>,
        constants: &ConstantValues,
    ) -> HashSet<String> {
        let mut dependencies = HashSet::new();
        for expression in declaration.dimension_expressions.iter().flatten() {
            if let Ok(code) = self.compile_dimension_expression_inner(
                expression,
                aliases,
                declaration.span,
                false,
            ) {
                dependencies.extend(self.dimension_dependency_names(&code, constants));
            }
        }
        dependencies
    }

    pub(super) fn resolve_declaration_dimensions(
        &mut self,
        declaration: &mut crate::hir::HirDeclaration,
        aliases: Option<&NameMap<String, u32>>,
        validate: bool,
        constants: &ConstantValues,
    ) -> bool {
        let previous_dimensions = declaration.dimensions.clone();
        for (index, expression) in declaration.dimension_expressions.iter().enumerate() {
            let Some(expression) = expression else {
                continue;
            };
            let result = self.compile_dimension_expression(expression, aliases, declaration.span);
            let value = result
                .map_err(|error| {
                    if validate {
                        self.diagnostics.push(error);
                    }
                })
                .ok()
                .and_then(
                    |code| match self.fold_dimension_initializer(&code, constants) {
                        Ok(Some(DeclarationValue::Integer(value))) => Some(value),
                        Ok(Some(DeclarationValue::String(_)) | None) => {
                            if validate {
                                self.diagnostics.push(Diagnostic::error(
                                    "E_DECLARATION_DIMENSION",
                                    format!(
                                        "{} dimension {expression:?} is not a constant integer",
                                        declaration.name
                                    ),
                                    declaration.span,
                                ));
                            }
                            None
                        }
                        Err(message) => {
                            if validate {
                                self.diagnostics.push(Diagnostic::error(
                                    "E_DECLARATION_DIMENSION",
                                    format!(
                                        "{} dimension {expression:?} {message}",
                                        declaration.name
                                    ),
                                    declaration.span,
                                ));
                            }
                            None
                        }
                    },
                );
            let Some(value) = value else {
                continue;
            };
            let Ok(value) = u32::try_from(value) else {
                if validate {
                    self.diagnostics.push(Diagnostic::error(
                        "E_DECLARATION_DIMENSION",
                        format!(
                            "{} dimension {expression:?} is outside the EmuEE range",
                            declaration.name
                        ),
                        declaration.span,
                    ));
                }
                continue;
            };
            if !(crate::DECLARATION_LIMITS.minimum_dimension
                ..=crate::DECLARATION_LIMITS.maximum_dimension)
                .contains(&value)
            {
                if validate {
                    self.diagnostics.push(Diagnostic::error(
                        "E_DECLARATION_DIMENSION",
                        format!(
                            "{} dimension {value} is outside the EmuEE range",
                            declaration.name
                        ),
                        declaration.span,
                    ));
                }
                continue;
            }
            declaration.dimensions[index] = value;
        }
        let capacity = declaration
            .dimensions
            .iter()
            .try_fold(1_u64, |total, value| total.checked_mul(u64::from(*value)))
            .unwrap_or(u64::MAX);
        if validate
            && !declaration.reference
            && capacity > crate::DECLARATION_LIMITS.maximum_elements
        {
            self.diagnostics.push(Diagnostic::error(
                "E_DECLARATION_ELEMENTS",
                format!("{} contains {capacity} elements", declaration.name),
                declaration.span,
            ));
        }
        if validate && declaration.constant && declaration.initial_values.len() as u64 != capacity {
            self.diagnostics.push(Diagnostic::error(
                "E_DECLARATION_CONST_INITIALIZER",
                format!(
                    "CONST declaration {} requires exactly {capacity} initializers",
                    declaration.name
                ),
                declaration.span,
            ));
        }
        previous_dimensions != declaration.dimensions
    }

    pub(super) fn declaration_header(
        declaration: &crate::hir::HirDeclaration,
    ) -> crate::VariableLayout {
        crate::VariableLayout {
            value_type: declaration.value_type,
            dimensions: declaration.dimensions.clone(),
            character: declaration.character,
            constant: declaration.constant,
            global: declaration.global,
            reference: declaration.reference,
            save_data: declaration.save_data,
            dynamic: declaration.dynamic,
            computed: crate::ComputedVariable::None,
            forbidden: false,
            default_int: 0,
            initial_values: Vec::new(),
            initializer_span: declaration.span,
        }
    }

    pub(super) fn validate_save_declarations(
        &mut self,
        declarations: &[crate::hir::HirDeclaration],
    ) {
        if self.project_config.system_save_in_binary {
            return;
        }
        for declaration in declarations
            .iter()
            .filter(|declaration| declaration.save_data)
        {
            let (code, message) = if declaration.character {
                (
                    "E_TEXT_SAVE_CHARACTER_DATA",
                    format!(
                        "{} requires binary saves because character SAVEDATA cannot use the text format",
                        declaration.name
                    ),
                )
            } else if declaration.value_type == crate::ValueType::String
                && declaration.dimensions.len() > 1
            {
                (
                    "E_TEXT_SAVE_STRING_RANK",
                    format!(
                        "{} requires binary saves because multidimensional string SAVEDATA cannot use the text format",
                        declaration.name
                    ),
                )
            } else {
                continue;
            };
            self.diagnostics
                .push(Diagnostic::error(code, message, declaration.span));
        }
    }

    pub(super) fn compile_declaration_initializers(
        &mut self,
        symbol: &str,
        declaration: &crate::hir::HirDeclaration,
        aliases: Option<&NameMap<String, u32>>,
        fold: bool,
    ) {
        let mut initial_values = Vec::with_capacity(declaration.initial_values.len());
        for source in &declaration.initial_values {
            let binding = self.expr_binding_options();
            let declaration_layouts = &self.declaration_layouts;
            let start = self.variables.len();
            let result = ExprCompiler::compile_named_with_options(
                source,
                &mut self.variables,
                &mut self.strings,
                aliases,
                Some(&self.expression_functions),
                Some(&self.resolved_index_names),
                Some(declaration_layouts),
                binding,
                declaration.span,
            );
            self.register_qualified_local_layouts(start, aliases);
            match result {
                Ok(mut code) => {
                    if declaration.constant
                        && let Some(aliases) = aliases
                    {
                        self.rewrite_initializer_aliases(&mut code, aliases, fold);
                    }
                    if let Err(message) = self.validate_initializer_builtin_types(&code) {
                        self.diagnostics.push(Diagnostic::error(
                            "E_BUILTIN_TYPE",
                            format!("{} initializer {message}", declaration.name),
                            declaration.span,
                        ));
                        continue;
                    }
                    if aliases.is_some()
                        && !declaration.constant
                        && let Err(message) = self
                            .validate_runtime_declaration_initializer(&code, declaration.dynamic)
                    {
                        self.diagnostics.push(Diagnostic::error(
                            "E_DIM_INITIALIZER_RUNTIME",
                            format!("{} initializer {message}", declaration.name),
                            declaration.span,
                        ));
                        continue;
                    } else if aliases.is_none() || declaration.constant {
                        if (fold || aliases.is_none())
                            && let Err(message) = self.validate_declaration_initializer(&code)
                        {
                            self.diagnostics.push(Diagnostic::error(
                                "E_DIM_INITIALIZER_CONSTANT",
                                format!("{} initializer {message}", declaration.name),
                                declaration.span,
                            ));
                            continue;
                        }
                        if !fold {
                            initial_values.push(code);
                            continue;
                        }
                        let preserve = self.initializer_translation_effectful(&code);
                        let prepared = preserve
                            .then(|| self.prepare_translation_initializer(&code, symbol))
                            .flatten();
                        match self.fold_declaration_initializer(&code) {
                            Ok(_) if prepared.is_some() => {
                                code = prepared.expect("checked initializer")
                            }
                            Ok(Some(_)) if preserve => {
                                self.diagnostics.push(Diagnostic::error(
                                    "E_DIM_INITIALIZER_EVALUATION",
                                    format!("{} initializer has translation effects that cannot be preserved", declaration.name),
                                    declaration.span,
                                ));
                                continue;
                            }
                            Ok(Some(DeclarationValue::Integer(value))) => {
                                code = smallvec::smallvec![crate::ExprOp::Int(value)];
                            }
                            Ok(Some(DeclarationValue::String(value))) => {
                                if let Some(value) = value.as_str() {
                                    code = smallvec::smallvec![crate::ExprOp::String(
                                        self.strings.intern(value)
                                    )];
                                }
                            }
                            Ok(None) => {}
                            Err(message) => {
                                self.diagnostics.push(Diagnostic::error(
                                    "E_DIM_INITIALIZER_EVALUATION",
                                    format!("{} initializer {message}", declaration.name),
                                    declaration.span,
                                ));
                                continue;
                            }
                        }
                    }
                    let valid = match code.as_slice() {
                        [crate::ExprOp::Int(_)]
                            if declaration.value_type == crate::ValueType::String =>
                        {
                            false
                        }
                        [crate::ExprOp::String(_)]
                            if declaration.value_type == crate::ValueType::Integer =>
                        {
                            false
                        }
                        [crate::ExprOp::Int(_)] | [crate::ExprOp::String(_)] => true,
                        _ => true,
                    };
                    if valid {
                        initial_values.push(code);
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            "E_DIM_INITIALIZER_TYPE",
                            format!(
                                "{} initializer does not match its declared type",
                                declaration.name
                            ),
                            declaration.span,
                        ));
                    }
                }
                Err(error) => self.diagnostics.push(error),
            }
        }
        let capacity = declaration
            .dimensions
            .iter()
            .try_fold(1_usize, |size, value| size.checked_mul(*value as usize))
            .unwrap_or(0);
        if capacity != 0 && initial_values.len() > capacity {
            self.diagnostics.push(Diagnostic::error(
                "E_DIM_INITIALIZER_LENGTH",
                format!(
                    "{} has {} initializers for {capacity} elements",
                    declaration.name,
                    initial_values.len()
                ),
                declaration.span,
            ));
        }
        if let Some(layout) = self.declaration_layouts.get_mut(symbol) {
            layout.initial_values = initial_values.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DeclarationValue, MAX_FOLDED_STRING_BYTES, fold_binary};
    use crate::BinaryOp;

    fn integer(value: i64) -> DeclarationValue {
        DeclarationValue::Integer(value)
    }

    fn string(value: &str) -> DeclarationValue {
        DeclarationValue::String(value.into())
    }

    #[test]
    fn compares_folded_strings_by_utf16_units() {
        assert_eq!(
            fold_binary(
                BinaryOp::Less,
                DeclarationValue::String("😀".into()),
                DeclarationValue::String("\u{e000}".into()),
            ),
            Ok(integer(1))
        );
    }

    #[test]
    fn concatenates_and_repeats_strings() {
        assert_eq!(
            fold_binary(BinaryOp::Add, string("A"), string("2")),
            Ok(string("A2"))
        );
        assert_eq!(
            fold_binary(BinaryOp::Mul, integer(3), string("ab")),
            Ok(string("ababab"))
        );
    }

    #[test]
    fn rejects_invalid_string_repetition_counts() {
        for count in [-1, 10_000] {
            assert_eq!(
                fold_binary(BinaryOp::Mul, string("x"), integer(count)),
                Err("string repetition count must be in 0..10000")
            );
        }
    }

    #[test]
    fn bounds_folded_string_concatenation_and_repetition() {
        let repeat_source = "x".repeat(MAX_FOLDED_STRING_BYTES / 9_999 + 1);
        assert_eq!(
            fold_binary(BinaryOp::Mul, string(&repeat_source), integer(9_999)),
            Err("constant string exceeds 16 MiB")
        );
        assert_eq!(
            fold_binary(
                BinaryOp::Add,
                string(&"x".repeat(MAX_FOLDED_STRING_BYTES)),
                string("x"),
            ),
            Err("constant string exceeds 16 MiB")
        );
    }

    #[test]
    fn rejects_zero_divisors() {
        assert_eq!(
            fold_binary(BinaryOp::Div, integer(1), integer(0)),
            Err("divides by zero")
        );
        assert_eq!(
            fold_binary(BinaryOp::Rem, integer(1), integer(0)),
            Err("takes a remainder by zero")
        );
    }

    #[test]
    fn integer_arithmetic_wraps() {
        assert_eq!(
            fold_binary(BinaryOp::Add, integer(i64::MAX), integer(1)),
            Ok(integer(i64::MIN))
        );
    }

    #[test]
    fn signed_division_and_remainder_overflow() {
        assert_eq!(
            fold_binary(BinaryOp::Div, integer(i64::MIN), integer(-1)),
            Err("signed integer division overflow")
        );
        assert_eq!(
            fold_binary(BinaryOp::Rem, integer(i64::MIN), integer(-1)),
            Err("signed integer remainder overflow")
        );
    }

    #[test]
    fn comparisons_preserve_value_domains() {
        assert_eq!(
            fold_binary(BinaryOp::Less, string("10"), string("2")),
            Ok(integer(1))
        );
        assert_eq!(
            fold_binary(BinaryOp::Less, string("10"), integer(2)),
            Err("binary operator operands have incompatible types")
        );
        assert_eq!(
            fold_binary(BinaryOp::Equal, string("1"), integer(1)),
            Err("binary operator operands have incompatible types")
        );
    }

    #[test]
    fn rejects_mixed_constant_binary_operands() {
        assert_eq!(
            fold_binary(BinaryOp::Add, string("A"), integer(2)),
            Err("binary operator operands have incompatible types")
        );
        assert_eq!(
            fold_binary(BinaryOp::Mul, string("A"), string("2")),
            Err("binary operator operands have incompatible types")
        );
    }
}
