use brera_model::{
    ArrayAggregate, ArrayAggregateExpr, ArrayCountExpr, ArrayFindExpr, ArrayMultiSortExExpr,
    ArrayPredicate, BinaryOp, BinaryRightFirstExpr, BuiltinColorMatrixExpr, BuiltinExpr,
    CharacterFindExpr, DataTableColumnNamesExpr, DataTableRowPairsExpr, DataTableRowRemoveExpr,
    DataTableRowWriteExpr, DataTableSelectExpr, DataTableToXmlExpr, DynamicMethodExpr,
    DynamicVarSetExpr, DynamicVariableExpr, DynamicVariableOperation, EnumerateFilesExpr,
    EnumerateNamesExpr, ExprCode, ExprOp, FunctionExpr, GetNumExpr, IndexedExpr, MapGetKeysExpr,
    MutateExpr, NameMatch, NameRegistry, RegexMatchExpr, ReplaceExpr, StringJoinExpr, TernaryExpr,
    UnaryOp, VariableId, VariableTarget, XmlAddExpr, XmlGetExpr, XmlRemoveExpr, XmlReplaceExpr,
    XmlSetExpr,
};

use super::lexer::{Lexer, Token};
use super::{ExprBindingOptions, ResolvedIndexNames};
use crate::{Diagnostic, Interner, NameMap, Span, ValueType};

use brera_model::__internal::MAX_EXPRESSION_DEPTH;

const MAX_RECURSIVE_TERMS: usize = 24;

struct ParsedArrayMultiSortEx {
    key: ExprCode,
    key_variable: Option<VariableId>,
    arrays: VariableId,
    ascending: Option<ExprCode>,
    fixed_length: Option<ExprCode>,
}

struct ParsedArrayCount {
    target: VariableTarget,
    value: ExprCode,
    upper: Option<ExprCode>,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
}

struct ParsedStringJoin {
    target: VariableTarget,
    delimiter: Option<ExprCode>,
    start: Option<ExprCode>,
    count: Option<ExprCode>,
}

struct ParsedCharacterFind {
    target: VariableTarget,
    value: ExprCode,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
}

struct ParsedArrayFind {
    target: VariableTarget,
    value: ExprCode,
    start: Option<ExprCode>,
    end: Option<ExprCode>,
    complete: Option<ExprCode>,
}

pub struct ExprCompiler<'a> {
    lexer: Lexer<'a>,
    current: Token,
    vars: &'a mut Interner,
    strings: &'a mut Interner,
    aliases: Option<&'a NameMap<String, VariableId>>,
    functions: Option<&'a NameMap<String, u32>>,
    index_names: Option<&'a ResolvedIndexNames>,
    variable_layouts: Option<&'a dyn super::VariableLayouts>,
    binding: ExprBindingOptions,
    index_context: Option<(VariableId, usize)>,
    partial_character_array_reference: bool,
    expression_depth: usize,
    recursive_terms: usize,
    span: Span,
}

impl<'a> ExprCompiler<'a> {
    fn normalize_identifier(&self, name: &str) -> String {
        if let Some((kind, owner)) = name.split_once('@') {
            let kind = if self.binding.ignore_case {
                crate::identifier::key(kind)
            } else {
                kind.to_owned()
            };
            if matches!(kind.as_str(), "LOCAL" | "LOCALS" | "ARG" | "ARGS") {
                return format!("{kind}@{}", self.normalize_function(owner));
            }
        }
        if self.binding.ignore_case {
            crate::identifier::key(name)
        } else {
            name.to_owned()
        }
    }

    fn normalize_function(&self, name: &str) -> String {
        if self.binding.function_ignore_case {
            crate::identifier::key(name)
        } else {
            name.to_owned()
        }
    }

    fn builtin(&self, name: &str) -> Option<&'static crate::BuiltinSpec> {
        if !self.binding.ignore_case && name != name.to_uppercase() {
            return None;
        }
        crate::builtin(name)
    }

    fn variable_layout(&self, variable: VariableId) -> Option<(bool, usize, ValueType)> {
        let name = self.vars.get(variable)?;
        self.variable_layouts
            .and_then(|layouts| layouts.layout(variable, name))
            .map(|layout| (layout.character, layout.dimensions.len(), layout.value_type))
            .or_else(|| {
                crate::variable::qualified_local_layout(name)
                    .map(|layout| (false, layout.dimensions.len(), layout.value_type))
            })
            .or_else(|| {
                (self.binding.ignore_case || name == name.to_uppercase())
                    .then(|| crate::variable(name))
                    .flatten()
                    .map(|layout| {
                        (
                            layout.character,
                            layout.dimensions.len(),
                            if layout.string {
                                ValueType::String
                            } else {
                                ValueType::Integer
                            },
                        )
                    })
            })
    }

    pub fn compile(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_resolved(text, vars, strings, None, span)
    }

    pub fn compile_resolved(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_linked(text, vars, strings, aliases, None, span)
    }

    pub fn compile_linked(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_named(text, vars, strings, aliases, functions, None, span)
    }

    pub fn compile_named(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_named_with_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            None,
            ExprBindingOptions::default(),
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compile_named_with_options(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        variable_layouts: Option<&'a dyn super::VariableLayouts>,
        binding: ExprBindingOptions,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        crate::form::with_form_scan_budget(text, || {
            let mut lexer = Lexer::new(text, binding.allow_full_space);
            let current = lexer.next();
            let mut compiler = Self {
                lexer,
                current,
                vars,
                strings,
                aliases,
                functions,
                index_names,
                variable_layouts,
                binding,
                index_context: None,
                partial_character_array_reference: false,
                expression_depth: 0,
                recursive_terms: 0,
                span,
            };
            let mut code = ExprCode::new();
            compiler.expression(0, &mut code)?;
            if compiler.current != Token::End {
                return Err(Diagnostic::error(
                    "E_EXPR_TRAILING",
                    "unexpected trailing expression token",
                    span,
                ));
            }
            code.shrink_to_fit();
            Ok(code)
        })
        .map_err(|_| crate::form::form_scan_limit(span))?
    }

    pub fn compile_target(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_resolved(text, vars, strings, None, span)
    }

    pub fn compile_target_resolved(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_named(text, vars, strings, aliases, None, span)
    }

    pub fn compile_target_named(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        index_names: Option<&'a ResolvedIndexNames>,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_contextual(text, vars, strings, aliases, None, index_names, 0, span)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compile_target_contextual(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        index_offset: usize,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_contextual_with_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            index_offset,
            None,
            ExprBindingOptions::default(),
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compile_target_contextual_with_options(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        index_offset: usize,
        variable_layouts: Option<&'a dyn super::VariableLayouts>,
        binding: ExprBindingOptions,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_contextual_reference_with_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            index_offset,
            variable_layouts,
            binding,
            false,
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn compile_array_reference_target_contextual_with_options(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        index_offset: usize,
        variable_layouts: Option<&'a dyn super::VariableLayouts>,
        binding: ExprBindingOptions,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        Self::compile_target_contextual_reference_with_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            index_offset,
            variable_layouts,
            binding,
            true,
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_target_contextual_reference_with_options(
        text: &'a str,
        vars: &'a mut Interner,
        strings: &'a mut Interner,
        aliases: Option<&'a NameMap<String, VariableId>>,
        functions: Option<&'a NameMap<String, u32>>,
        index_names: Option<&'a ResolvedIndexNames>,
        index_offset: usize,
        variable_layouts: Option<&'a dyn super::VariableLayouts>,
        binding: ExprBindingOptions,
        allow_partial_character_array_reference: bool,
        span: Span,
    ) -> Result<VariableTarget, Diagnostic> {
        crate::form::with_form_scan_budget(text, || {
            let mut lexer = Lexer::new(text.trim(), binding.allow_full_space);
            let current = lexer.next();
            let mut compiler = Self {
                lexer,
                current,
                vars,
                strings,
                aliases,
                functions,
                index_names,
                variable_layouts,
                binding,
                index_context: None,
                partial_character_array_reference: allow_partial_character_array_reference,
                expression_depth: 0,
                recursive_terms: 0,
                span,
            };
            let Token::Ident(name) = compiler.current.clone() else {
                return Err(Diagnostic::error(
                    "E_ASSIGN_TARGET",
                    "expected a variable name",
                    span,
                ));
            };
            let name = compiler.normalize_identifier(&name);
            let variable = compiler
                .aliases
                .and_then(|aliases| aliases.get(&name))
                .copied()
                .unwrap_or_else(|| compiler.vars.intern(name.clone()));
            compiler.bump();
            let indices = compiler.indices_from(Some(variable), index_offset)?;
            if compiler.current != Token::End {
                return Err(Diagnostic::error(
                    "E_ASSIGN_TARGET",
                    "unexpected token in assignment target",
                    span,
                ));
            }
            Ok(VariableTarget { variable, indices })
        })
        .map_err(|_| crate::form::form_scan_limit(span))?
    }

    fn expression(&mut self, min_precedence: u8, code: &mut ExprCode) -> Result<(), Diagnostic> {
        self.expression_mode(min_precedence, code, true)
    }

    fn expression_mode(
        &mut self,
        min_precedence: u8,
        code: &mut ExprCode,
        indexed: bool,
    ) -> Result<(), Diagnostic> {
        if self.expression_depth >= MAX_EXPRESSION_DEPTH {
            return Err(Diagnostic::error(
                "E_EXPR_DEPTH",
                "expression exceeds the nesting limit",
                self.span,
            ));
        }
        self.expression_depth += 1;
        let result = self.expression_mode_inner(min_precedence, code, indexed);
        self.expression_depth -= 1;
        result
    }

    fn expression_mode_inner(
        &mut self,
        min_precedence: u8,
        code: &mut ExprCode,
        indexed: bool,
    ) -> Result<(), Diagnostic> {
        let start = code.len();
        let mut right_first_depth = 0;
        let prefix_mutation = match &self.current {
            Token::Operator(operator) if matches!(operator.as_str(), "++" | "--") => {
                let delta = if operator == "++" { 1 } else { -1 };
                self.bump();
                Some(delta)
            }
            _ => None,
        };
        self.prefix(code, indexed)?;
        if let Some(delta) = prefix_mutation {
            let Some(target) = expression_variable_target(&code[start..]) else {
                return Err(Diagnostic::error(
                    "E_EXPR_MUTATION_TARGET",
                    "increment and decrement require a mutable variable",
                    self.span,
                ));
            };
            code.truncate(start);
            code.push(ExprOp::Mutate(Box::new(MutateExpr {
                target,
                delta,
                postfix: false,
            })));
        }
        if indexed
            && let Token::Operator(operator) = &self.current
            && matches!(operator.as_str(), "++" | "--")
        {
            let delta = if operator == "++" { 1 } else { -1 };
            let Some(target) = expression_variable_target(&code[start..]) else {
                return Err(Diagnostic::error(
                    "E_EXPR_MUTATION_TARGET",
                    "increment and decrement require a mutable variable",
                    self.span,
                ));
            };
            self.bump();
            code.truncate(start);
            code.push(ExprOp::Mutate(Box::new(MutateExpr {
                target,
                delta,
                postfix: true,
            })));
        }
        while let Token::Operator(operator) = &self.current {
            let Some((precedence, op)) = binary(operator) else {
                break;
            };
            if precedence < min_precedence {
                break;
            }
            self.bump();
            if matches!(
                op,
                BinaryOp::LogicalAnd
                    | BinaryOp::LogicalOr
                    | BinaryOp::LogicalNand
                    | BinaryOp::LogicalNor
            ) {
                let mut right = ExprCode::new();
                self.expression_mode(precedence + 1, &mut right, indexed)?;
                right.shrink_to_fit();
                code.push(match op {
                    BinaryOp::LogicalAnd => ExprOp::LogicalAnd(Box::new(right)),
                    BinaryOp::LogicalOr => ExprOp::LogicalOr(Box::new(right)),
                    BinaryOp::LogicalNand => ExprOp::LogicalNand(Box::new(right)),
                    BinaryOp::LogicalNor => ExprOp::LogicalNor(Box::new(right)),
                    _ => unreachable!(),
                });
            } else if matches!(op, BinaryOp::Div | BinaryOp::Rem) {
                right_first_depth += 1;
                if right_first_depth + self.expression_depth >= MAX_EXPRESSION_DEPTH {
                    return Err(Diagnostic::error(
                        "E_EXPR_DEPTH",
                        "expression exceeds the nesting limit",
                        self.span,
                    ));
                }
                let mut right = ExprCode::new();
                self.expression_mode(precedence + 1, &mut right, indexed)?;
                right.shrink_to_fit();
                let left: ExprCode = code.drain(start..).collect();
                code.extend(right);
                code.push(ExprOp::BinaryRightFirst(Box::new(BinaryRightFirstExpr {
                    operation: op,
                    left,
                })));
            } else {
                self.expression_mode(precedence + 1, code, indexed)?;
                code.push(ExprOp::Binary(op));
            }
        }
        while min_precedence == 0 && self.current == Token::Question {
            self.bump();
            let mut yes = ExprCode::new();
            self.expression_mode(1, &mut yes, indexed)?;
            yes.shrink_to_fit();
            if self.current != Token::Hash {
                return Err(Diagnostic::error(
                    "E_EXPR_TERNARY",
                    "ternary expression is missing #",
                    self.span,
                ));
            }
            self.bump();
            let mut no = ExprCode::new();
            self.expression_mode(1, &mut no, indexed)?;
            no.shrink_to_fit();
            code.push(ExprOp::Ternary(Box::new(TernaryExpr { yes, no })));
        }
        Ok(())
    }

    fn prefix(&mut self, code: &mut ExprCode, indexed: bool) -> Result<(), Diagnostic> {
        if self.current == Token::LeftParen {
            self.bump();
            self.expression_mode(0, code, true)?;
            if self.current != Token::RightParen {
                return Err(Diagnostic::error(
                    "E_EXPR_PAREN",
                    format!("missing closing parenthesis before {:?}", self.current),
                    self.span,
                ));
            }
            self.bump();
            return Ok(());
        }
        if self.recursive_terms >= MAX_RECURSIVE_TERMS {
            return Err(Diagnostic::error(
                "E_EXPR_DEPTH",
                "expression exceeds the recursive term limit",
                self.span,
            ));
        }
        self.recursive_terms += 1;
        let result = self.prefix_term(code, indexed);
        self.recursive_terms -= 1;
        result
    }

    fn prefix_term(&mut self, code: &mut ExprCode, indexed: bool) -> Result<(), Diagnostic> {
        match self.current.clone() {
            Token::Int(value) => {
                code.push(ExprOp::Int(value));
                self.bump();
            }
            Token::InvalidNumber(value) => {
                return Err(Diagnostic::error(
                    "E_EXPR_NUMBER",
                    format!("invalid integer literal {value}"),
                    self.span,
                ));
            }
            Token::InvalidString(message) => {
                return Err(Diagnostic::error("E_EXPR_STRING", message, self.span));
            }
            Token::InvalidIdentifier => {
                return Err(Diagnostic::error(
                    "E_EXPR_IDENTIFIER",
                    "identifier contains a control character",
                    self.span,
                ));
            }
            Token::String(value) => {
                code.push(super::string_op(
                    self.strings,
                    &value,
                    self.binding.escaped_utf16,
                    self.binding.translations_enabled,
                ));
                self.bump();
            }
            Token::FormString(value) => {
                self.bump();
                let variable_layouts = self.variable_layouts;
                let binding = self.binding;
                code.extend(crate::FormCompiler::compile_named_with_form_options(
                    &value,
                    self.vars,
                    self.strings,
                    self.aliases,
                    self.functions,
                    self.index_names,
                    variable_layouts,
                    binding,
                    binding.expand_triple_symbols,
                    self.span,
                )?);
            }
            Token::UnresolvedRename(value) => {
                code.push(ExprOp::DynamicMethod(Box::new(DynamicMethodExpr {
                    string_result: false,
                    name: smallvec::smallvec![ExprOp::String(self.strings.intern(value))],
                    fallback: None,
                    arguments: Vec::new(),
                })));
                self.bump();
            }
            Token::Ident(value) => {
                let name = self.normalize_identifier(&value);
                let function_name = self.normalize_function(&value);
                self.bump();
                if self.current != Token::LeftParen
                    && (!indexed || self.current != Token::Colon)
                    && let Some(context) = self.index_context
                    && let Some(tables) = self.index_names
                {
                    let index_name = value.clone();
                    if let Some(index) = tables
                        .get(&context)
                        .and_then(|table| table.get(&index_name))
                        .copied()
                    {
                        code.push(ExprOp::Int(index));
                        return Ok(());
                    }
                    if self.current != Token::Colon
                        && tables
                            .get(&(context.0, context.1 + 1))
                            .is_some_and(|table| table.contains_key(&index_name))
                    {
                        code.push(ExprOp::String(self.strings.intern(value)));
                        return Ok(());
                    }
                }
                if self.current == Token::LeftParen {
                    if let Some(function) = self
                        .functions
                        .and_then(|functions| functions.get(&function_name))
                        .copied()
                    {
                        self.bump();
                        let mut arguments = self.call_arguments(true)?;
                        if arguments.last().is_some_and(Option::is_none) {
                            arguments.pop();
                        }
                        code.push(ExprOp::Function(Box::new(FunctionExpr {
                            function,
                            arguments,
                        })));
                        return Ok(());
                    }
                    let Some(spec) = self.builtin(&name) else {
                        self.bump();
                        let mut arguments = self.call_arguments(true)?;
                        if arguments.last().is_some_and(Option::is_none) {
                            arguments.pop();
                        }
                        code.push(ExprOp::DynamicMethod(Box::new(DynamicMethodExpr {
                            string_result: false,
                            name: smallvec::smallvec![ExprOp::String(
                                self.strings.intern(function_name)
                            )],
                            fallback: None,
                            arguments,
                        })));
                        return Ok(());
                    };
                    if !matches!(
                        spec.kind,
                        crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                    ) {
                        return Err(Diagnostic::error(
                            "E_EXPR_CALL_KIND",
                            format!("{name} is not documented as an expression builtin"),
                            self.span,
                        ));
                    }
                    self.validate_builtin_implementation(spec)?;
                    self.bump();
                    if name == "TR_NAME" {
                        if self.current == Token::RightParen {
                            self.bump();
                            self.validate_builtin_arity(spec, 0)?;
                        }
                        let arguments = self.tr_name_arguments()?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        code.push(ExprOp::Builtin(Box::new(BuiltinExpr {
                            builtin: spec.id,
                            arguments,
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "GDRAWG" | "GDRAWSPRITE") {
                        let matrix_arity = if name == "GDRAWG" { 11 } else { 7 };
                        let mut arguments = self.call_arguments_with_partial_character_array(
                            false,
                            Some(matrix_arity - 1),
                        )?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        if arguments.len() == matrix_arity {
                            let error = if name == "GDRAWG" {
                                "E_GDRAWG_COLOR_MATRIX"
                            } else {
                                "E_GDRAWSPRITE_COLOR_MATRIX"
                            };
                            let matrix = arguments
                                .pop()
                                .flatten()
                                .and_then(|value| expression_variable_target(&value))
                                .ok_or_else(|| {
                                    Diagnostic::error(
                                        error,
                                        format!(
                                            "{name} color matrix must be an integer array variable"
                                        ),
                                        self.span,
                                    )
                                })?;
                            code.push(ExprOp::BuiltinColorMatrix(Box::new(
                                BuiltinColorMatrixExpr {
                                    builtin: spec.id,
                                    arguments: arguments
                                        .into_iter()
                                        .map(|argument| argument.unwrap_or_default())
                                        .collect(),
                                    matrix,
                                },
                            )));
                            return Ok(());
                        }
                        code.push(ExprOp::Builtin(Box::new(BuiltinExpr {
                            builtin: spec.id,
                            arguments: arguments
                                .into_iter()
                                .map(|argument| argument.unwrap_or_default())
                                .collect(),
                        })));
                        return Ok(());
                    }
                    if name == "ARRAYMSORT" {
                        let arrays = self.reference_arguments()?;
                        self.validate_builtin_arity(spec, arrays.len())?;
                        code.push(ExprOp::ArrayMultiSort(Box::new(arrays)));
                        return Ok(());
                    }
                    if name == "REPLACE" {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let source = arguments.next().flatten().unwrap_or_default();
                        let pattern = arguments.next().flatten().unwrap_or_default();
                        let replacement = arguments.next().flatten().unwrap_or_default();
                        let replacement_variable =
                            expression_variable_target(&replacement).map(|target| target.variable);
                        code.push(ExprOp::Replace(Box::new(ReplaceExpr {
                            source,
                            pattern,
                            replacement,
                            replacement_variable,
                            mode: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if name == "ARRAYMSORTEX" {
                        let arguments = self.array_multi_sort_ex_arguments()?;
                        let arity = 2
                            + usize::from(arguments.ascending.is_some())
                            + usize::from(arguments.fixed_length.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::ArrayMultiSortEx(Box::new(ArrayMultiSortExExpr {
                            key: arguments.key,
                            key_variable: arguments.key_variable,
                            arrays: arguments.arrays,
                            ascending: arguments.ascending,
                            fixed_length: arguments.fixed_length,
                        })));
                        return Ok(());
                    }
                    if name == "GETNUM" {
                        let (variable, key, dimension) = self.get_num_arguments()?;
                        let arity = 2 + usize::from(dimension.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::GetNum(Box::new(GetNumExpr {
                            variable,
                            key,
                            dimension,
                        })));
                        return Ok(());
                    }
                    if matches!(
                        name.as_str(),
                        "SUMARRAY"
                            | "SUMCARRAY"
                            | "MAXARRAY"
                            | "MAXCARRAY"
                            | "MINARRAY"
                            | "MINCARRAY"
                    ) {
                        let (target, start, end) = self.array_aggregate_arguments(&name)?;
                        let arity = 1 + usize::from(start.is_some()) + usize::from(end.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::ArrayAggregate(Box::new(ArrayAggregateExpr {
                            operation: if name.starts_with("SUM") {
                                ArrayAggregate::Sum
                            } else if name.starts_with("MAX") {
                                ArrayAggregate::Maximum
                            } else {
                                ArrayAggregate::Minimum
                            },
                            target,
                            start,
                            end,
                            across_characters: name.contains("CARRAY"),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "XML_REPLACE" | "XML_REPLACE_BYNAME") {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let whole_document = name == "XML_REPLACE" && arguments.len() == 2;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_REPLACE_ARGS",
                                format!("{name} requires an XML source"),
                                self.span,
                            ));
                        };
                        let source_target = if whole_document {
                            None
                        } else {
                            expression_variable_target(&source)
                        };
                        let first = arguments.next().flatten();
                        let (path, replacement) = if whole_document {
                            let Some(replacement) = first else {
                                return Err(Diagnostic::error(
                                    "E_XML_REPLACE_ARGS",
                                    "XML_REPLACE requires replacement XML",
                                    self.span,
                                ));
                            };
                            (None, replacement)
                        } else {
                            let Some(path) = first else {
                                return Err(Diagnostic::error(
                                    "E_XML_REPLACE_ARGS",
                                    format!("{name} requires an XPath"),
                                    self.span,
                                ));
                            };
                            let Some(Some(replacement)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_XML_REPLACE_ARGS",
                                    format!("{name} requires replacement XML"),
                                    self.span,
                                ));
                            };
                            (Some(path), replacement)
                        };
                        code.push(ExprOp::XmlReplace(Box::new(XmlReplaceExpr {
                            by_name: name.ends_with("_BYNAME"),
                            whole_document,
                            source,
                            source_target,
                            path,
                            replacement,
                            set_all: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if matches!(
                        name.as_str(),
                        "XML_ADDNODE"
                            | "XML_ADDNODE_BYNAME"
                            | "XML_ADDATTRIBUTE"
                            | "XML_ADDATTRIBUTE_BYNAME"
                    ) {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let attribute = name.contains("ATTRIBUTE");
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_ADD_ARGS",
                                format!("{name} requires an XML source"),
                                self.span,
                            ));
                        };
                        let source_target = expression_variable_target(&source);
                        let Some(Some(path)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_ADD_ARGS",
                                format!("{name} requires an XPath"),
                                self.span,
                            ));
                        };
                        let Some(Some(payload)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_ADD_ARGS",
                                format!("{name} requires a node or attribute name"),
                                self.span,
                            ));
                        };
                        let first_optional = arguments.next().flatten();
                        code.push(ExprOp::XmlAdd(Box::new(XmlAddExpr {
                            by_name: name.ends_with("_BYNAME"),
                            attribute,
                            source,
                            source_target,
                            path,
                            payload,
                            attribute_value: attribute.then_some(first_optional.clone()).flatten(),
                            method: if attribute {
                                arguments.next().flatten()
                            } else {
                                first_optional
                            },
                            set_all: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if name == "STRJOIN" {
                        let arguments = self.string_join_arguments(&name)?;
                        let arity = 1
                            + usize::from(arguments.delimiter.is_some())
                            + usize::from(arguments.start.is_some())
                            + usize::from(arguments.count.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::StringJoin(Box::new(StringJoinExpr {
                            target: arguments.target,
                            delimiter: arguments.delimiter,
                            start: arguments.start,
                            count: arguments.count,
                        })));
                        return Ok(());
                    }
                    if name == "MAP_GETKEYS" {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(map_name)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_MAP_GETKEYS_ARGS",
                                "MAP_GETKEYS requires a map name",
                                self.span,
                            ));
                        };
                        let second = arguments.next().flatten();
                        let third = arguments.next().flatten();
                        let (output, do_output) = if let Some(do_output) = third {
                            let Some(output) =
                                second.as_deref().and_then(expression_variable_target)
                            else {
                                return Err(Diagnostic::error(
                                    "E_MAP_GETKEYS_TARGET",
                                    "MAP_GETKEYS output must be a string array variable",
                                    self.span,
                                ));
                            };
                            (
                                Some(VariableTarget {
                                    variable: output.variable,
                                    indices: Vec::new(),
                                }),
                                Some(do_output),
                            )
                        } else {
                            (None, second)
                        };
                        code.push(ExprOp::MapGetKeys(Box::new(MapGetKeysExpr {
                            name: map_name,
                            output,
                            do_output,
                        })));
                        return Ok(());
                    }
                    if name == "DT_SELECT" {
                        let arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(table_name)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_DT_SELECT_ARGS",
                                "DT_SELECT requires a DataTable name",
                                self.span,
                            ));
                        };
                        let filter = arguments.next().flatten();
                        let sort = arguments.next().flatten();
                        let output = match arguments.next().flatten() {
                            Some(output) => {
                                let Some(output) = expression_variable_target(&output)
                                    .filter(|target| target.indices.len() <= 1)
                                else {
                                    return Err(Diagnostic::error(
                                        "E_DT_SELECT_TARGET",
                                        "DT_SELECT output must be an integer array variable",
                                        self.span,
                                    ));
                                };
                                Some(VariableTarget {
                                    variable: output.variable,
                                    indices: Vec::new(),
                                })
                            }
                            None => None,
                        };
                        code.push(ExprOp::DataTableSelect(Box::new(DataTableSelectExpr {
                            name: table_name,
                            filter,
                            sort,
                            output,
                        })));
                        return Ok(());
                    }
                    if name == "DT_COLUMN_NAMES" {
                        let arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(table_name)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_DT_COLUMN_NAMES_ARGS",
                                "DT_COLUMN_NAMES requires a DataTable name",
                                self.span,
                            ));
                        };
                        let output = match arguments.next().flatten() {
                            Some(output) => {
                                let Some(output) = expression_variable_target(&output) else {
                                    return Err(Diagnostic::error(
                                        "E_DT_COLUMN_NAMES_TARGET",
                                        "DT_COLUMN_NAMES output must be a string array variable",
                                        self.span,
                                    ));
                                };
                                Some(output.variable)
                            }
                            None => None,
                        };
                        code.push(ExprOp::DataTableColumnNames(Box::new(
                            DataTableColumnNamesExpr {
                                name: table_name,
                                output,
                            },
                        )));
                        return Ok(());
                    }
                    if name == "DT_ROW_REMOVE" {
                        let arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        if arguments.len() == 3 {
                            let mut arguments = arguments.into_iter();
                            let Some(Some(table_name)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_REMOVE_ARGS",
                                    "DT_ROW_REMOVE requires a DataTable name",
                                    self.span,
                                ));
                            };
                            let ids = arguments.next().flatten().and_then(|ids| {
                                expression_variable_target(&ids)
                                    .filter(|target| target.indices.is_empty())
                            });
                            let Some(ids) = ids else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_REMOVE_TARGET",
                                    "DT_ROW_REMOVE ids must be an integer array variable",
                                    self.span,
                                ));
                            };
                            let Some(Some(count)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_REMOVE_ARGS",
                                    "DT_ROW_REMOVE requires an id count",
                                    self.span,
                                ));
                            };
                            code.push(ExprOp::DataTableRowRemove(Box::new(
                                DataTableRowRemoveExpr {
                                    name: table_name,
                                    ids: ids.variable,
                                    count,
                                },
                            )));
                            return Ok(());
                        }
                        code.push(ExprOp::Builtin(Box::new(BuiltinExpr {
                            builtin: spec.id,
                            arguments: arguments
                                .into_iter()
                                .map(|argument| argument.unwrap_or_default())
                                .collect(),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "DT_ROW_ADD" | "DT_ROW_SET") {
                        let mut arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let set = name == "DT_ROW_SET";
                        let base = if set { 2 } else { 1 };
                        if arguments.last().is_some_and(Option::is_none)
                            && !(arguments.len() - base).is_multiple_of(2)
                        {
                            arguments.pop();
                        }
                        let array_arity = if set { 5 } else { 4 };
                        if arguments.len() == array_arity {
                            let mut arguments = arguments.into_iter();
                            let Some(Some(table_name)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_WRITE_ARGS",
                                    format!("{name} requires a DataTable name"),
                                    self.span,
                                ));
                            };
                            let id = if set {
                                let Some(Some(id)) = arguments.next() else {
                                    return Err(Diagnostic::error(
                                        "E_DT_ROW_WRITE_ARGS",
                                        "DT_ROW_SET requires a row id",
                                        self.span,
                                    ));
                                };
                                Some(id)
                            } else {
                                None
                            };
                            let reference = |argument: Option<ExprCode>| {
                                argument.and_then(|argument| {
                                    expression_variable_target(&argument)
                                        .filter(|target| target.indices.is_empty())
                                        .map(|target| target.variable)
                                })
                            };
                            let columns = reference(arguments.next().flatten());
                            let values = reference(arguments.next().flatten());
                            let (Some(columns), Some(values)) = (columns, values) else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_WRITE_TARGET",
                                    format!(
                                        "{name} array overload requires column and value arrays"
                                    ),
                                    self.span,
                                ));
                            };
                            let Some(Some(count)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_WRITE_ARGS",
                                    format!("{name} array overload requires a count"),
                                    self.span,
                                ));
                            };
                            code.push(ExprOp::DataTableRowWrite(Box::new(DataTableRowWriteExpr {
                                set,
                                name: table_name,
                                id,
                                columns,
                                values,
                                count,
                            })));
                            return Ok(());
                        }
                        if arguments.len() < base || !(arguments.len() - base).is_multiple_of(2) {
                            return Err(Diagnostic::error(
                                "E_BUILTIN_ARITY",
                                format!("{name} requires complete column/value pairs"),
                                self.span,
                            ));
                        }
                        let mut arguments = arguments.into_iter();
                        let Some(Some(table_name)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_DT_ROW_WRITE_ARGS",
                                format!("{name} requires a DataTable name"),
                                self.span,
                            ));
                        };
                        let id = if set {
                            let Some(Some(id)) = arguments.next() else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_WRITE_ARGS",
                                    "DT_ROW_SET requires a row id",
                                    self.span,
                                ));
                            };
                            Some(id)
                        } else {
                            None
                        };
                        let mut pairs = Vec::with_capacity(arguments.len() / 2);
                        while let Some(column) = arguments.next() {
                            let Some(column) = column else {
                                return Err(Diagnostic::error(
                                    "E_DT_ROW_WRITE_ARGS",
                                    format!("{name} column name cannot be omitted"),
                                    self.span,
                                ));
                            };
                            pairs.push((column, arguments.next().flatten()));
                        }
                        code.push(ExprOp::DataTableRowPairs(Box::new(DataTableRowPairsExpr {
                            set,
                            name: table_name,
                            id,
                            pairs,
                        })));
                        return Ok(());
                    }
                    if name == "DT_TOXML" {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(table_name)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_DT_XML_ARGS",
                                "DT_TOXML requires a DataTable name",
                                self.span,
                            ));
                        };
                        let schema_output = match arguments.next().flatten() {
                            Some(output) => {
                                let Some(output) = expression_variable_target(&output) else {
                                    return Err(Diagnostic::error(
                                        "E_DT_XML_TARGET",
                                        "DT_TOXML schema output must be a string array variable",
                                        self.span,
                                    ));
                                };
                                Some(crate::VariableTarget {
                                    variable: output.variable,
                                    indices: Vec::new(),
                                })
                            }
                            None => None,
                        };
                        code.push(ExprOp::DataTableToXml(Box::new(DataTableToXmlExpr {
                            name: table_name,
                            schema_output,
                        })));
                        return Ok(());
                    }
                    if name == "REGEXPMATCH" {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_REGEXPMATCH_ARGS",
                                "REGEXPMATCH requires a source string",
                                self.span,
                            ));
                        };
                        let Some(Some(pattern)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_REGEXPMATCH_ARGS",
                                "REGEXPMATCH requires a pattern string",
                                self.span,
                            ));
                        };
                        let third = arguments.next().flatten();
                        let fourth = arguments.next().flatten();
                        let (output, group_count, matches) = if let Some(matches) = fourth {
                            let Some(group_count) =
                                third.as_deref().and_then(expression_variable_target)
                            else {
                                return Err(Diagnostic::error(
                                    "E_REGEXPMATCH_GROUP_COUNT",
                                    "REGEXPMATCH group count must be a variable",
                                    self.span,
                                ));
                            };
                            let Some(matches) = expression_variable_target(&matches) else {
                                return Err(Diagnostic::error(
                                    "E_REGEXPMATCH_OUTPUT",
                                    "REGEXPMATCH matches output must be an array variable",
                                    self.span,
                                ));
                            };
                            (
                                None,
                                Some(group_count),
                                Some(VariableTarget {
                                    variable: matches.variable,
                                    indices: Vec::new(),
                                }),
                            )
                        } else {
                            (third, None, None)
                        };
                        code.push(ExprOp::RegexMatch(Box::new(RegexMatchExpr {
                            source,
                            pattern,
                            output,
                            group_count,
                            matches,
                        })));
                        return Ok(());
                    }
                    if matches!(
                        name.as_str(),
                        "MATCH" | "CMATCH" | "INRANGEARRAY" | "INRANGECARRAY"
                    ) {
                        let arguments = self.array_count_arguments(&name)?;
                        let arity = 2
                            + usize::from(arguments.upper.is_some())
                            + usize::from(arguments.start.is_some())
                            + usize::from(arguments.end.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::ArrayCount(Box::new(ArrayCountExpr {
                            predicate: if name.contains("INRANGE") {
                                ArrayPredicate::InRange
                            } else {
                                ArrayPredicate::Match
                            },
                            target: arguments.target,
                            value: arguments.value,
                            upper: arguments.upper,
                            start: arguments.start,
                            end: arguments.end,
                            across_characters: name.starts_with('C') || name.contains("CARRAY"),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "FINDCHARA" | "FINDLASTCHARA") {
                        let arguments = self.character_find_arguments(&name)?;
                        let arity = 2
                            + usize::from(arguments.start.is_some())
                            + usize::from(arguments.end.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::CharacterFind(Box::new(CharacterFindExpr {
                            target: arguments.target,
                            value: arguments.value,
                            start: arguments.start,
                            end: arguments.end,
                            last: name == "FINDLASTCHARA",
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "FINDELEMENT" | "FINDLASTELEMENT") {
                        let arguments = self.array_find_arguments(&name)?;
                        let arity = 2
                            + usize::from(arguments.start.is_some())
                            + usize::from(arguments.end.is_some())
                            + usize::from(arguments.complete.is_some());
                        self.validate_builtin_arity(spec, arity)?;
                        code.push(ExprOp::ArrayFind(Box::new(ArrayFindExpr {
                            target: arguments.target,
                            value: arguments.value,
                            start: arguments.start,
                            end: arguments.end,
                            complete: arguments.complete,
                            last: name == "FINDLASTELEMENT",
                        })));
                        return Ok(());
                    }
                    if name == "VARSETEX" {
                        let arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(target)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_VARSETEX_ARGS",
                                "VARSETEX requires a variable-name string",
                                self.span,
                            ));
                        };
                        code.push(ExprOp::DynamicVarSet(Box::new(DynamicVarSetExpr {
                            name: target,
                            value: arguments.next().flatten(),
                            set_all_dimensions: arguments.next().flatten(),
                            start: arguments.next().flatten(),
                            end: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "GETVAR" | "GETVARS" | "SETVAR") {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(target)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_DYNAMIC_VARIABLE_ARGS",
                                format!("{name} requires a variable-name string"),
                                self.span,
                            ));
                        };
                        let value = arguments.next().flatten();
                        code.push(ExprOp::DynamicVariable(Box::new(DynamicVariableExpr {
                            operation: match name.as_str() {
                                "GETVAR" => DynamicVariableOperation::GetInteger,
                                "GETVARS" => DynamicVariableOperation::GetString,
                                _ => DynamicVariableOperation::Set,
                            },
                            name: target,
                            value,
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "XML_GET" | "XML_GET_BYNAME") {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_GET_ARGS",
                                format!("{name} requires an XML source"),
                                self.span,
                            ));
                        };
                        let Some(Some(path)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_GET_ARGS",
                                format!("{name} requires an XPath"),
                                self.span,
                            ));
                        };
                        let output_argument = arguments.next().flatten();
                        let output_variable = output_argument
                            .as_deref()
                            .and_then(expression_variable_target)
                            .map(|target| target.variable);
                        let output_argument = output_variable
                            .filter(|variable| {
                                self.variable_layout(*variable).is_some_and(
                                    |(character, rank, value_type)| {
                                        !character && rank == 1 && value_type == ValueType::String
                                    },
                                )
                            })
                            .map_or(output_argument, |variable| {
                                Some(smallvec::smallvec![ExprOp::Load(variable)])
                            });
                        code.push(ExprOp::XmlGet(Box::new(XmlGetExpr {
                            by_name: name == "XML_GET_BYNAME",
                            source,
                            path,
                            output_argument,
                            output_variable,
                            output_style: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "XML_SET" | "XML_SET_BYNAME") {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_SET_ARGS",
                                format!("{name} requires an XML source"),
                                self.span,
                            ));
                        };
                        let source_target = expression_variable_target(&source);
                        let Some(Some(path)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_SET_ARGS",
                                format!("{name} requires an XPath"),
                                self.span,
                            ));
                        };
                        let Some(Some(value)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_SET_ARGS",
                                format!("{name} requires a value"),
                                self.span,
                            ));
                        };
                        code.push(ExprOp::XmlSet(Box::new(XmlSetExpr {
                            by_name: name == "XML_SET_BYNAME",
                            source,
                            source_target,
                            path,
                            value,
                            set_all: arguments.next().flatten(),
                            style: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if matches!(
                        name.as_str(),
                        "XML_REMOVENODE"
                            | "XML_REMOVENODE_BYNAME"
                            | "XML_REMOVEATTRIBUTE"
                            | "XML_REMOVEATTRIBUTE_BYNAME"
                    ) {
                        let arguments = self.call_arguments(false)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(source)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_REMOVE_ARGS",
                                format!("{name} requires an XML source"),
                                self.span,
                            ));
                        };
                        let source_target = expression_variable_target(&source);
                        let Some(Some(path)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_XML_REMOVE_ARGS",
                                format!("{name} requires an XPath"),
                                self.span,
                            ));
                        };
                        code.push(ExprOp::XmlRemove(Box::new(XmlRemoveExpr {
                            by_name: name.ends_with("_BYNAME"),
                            attribute: name.contains("ATTRIBUTE"),
                            source,
                            source_target,
                            path,
                            set_all: arguments.next().flatten(),
                        })));
                        return Ok(());
                    }
                    if matches!(name.as_str(), "GETMETH" | "GETMETHS") {
                        let arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let mut arguments = arguments.into_iter();
                        let Some(Some(target)) = arguments.next() else {
                            return Err(Diagnostic::error(
                                "E_GETMETH_ARGS",
                                format!("{name} requires a function-name string"),
                                self.span,
                            ));
                        };
                        code.push(ExprOp::DynamicMethod(Box::new(DynamicMethodExpr {
                            string_result: name == "GETMETHS",
                            name: target,
                            fallback: arguments.next().flatten(),
                            arguments: arguments.collect(),
                        })));
                        return Ok(());
                    }
                    if name.starts_with("ENUMFUNC")
                        || name.starts_with("ENUMMACRO")
                        || name.starts_with("ENUMVAR")
                    {
                        let (keyword, output) = self.enumerate_name_arguments(&name)?;
                        code.push(ExprOp::EnumerateNames(Box::new(EnumerateNamesExpr {
                            registry: match name.as_str() {
                                name if name.starts_with("ENUMFUNC") => NameRegistry::Function,
                                name if name.starts_with("ENUMMACRO") => NameRegistry::Macro,
                                _ => NameRegistry::Variable,
                            },
                            operation: match name.as_str() {
                                "ENUMFUNCBEGINSWITH"
                                | "ENUMMACROBEGINSWITH"
                                | "ENUMVARBEGINSWITH" => NameMatch::BeginsWith,
                                "ENUMFUNCENDSWITH" | "ENUMMACROENDSWITH" | "ENUMVARENDSWITH" => {
                                    NameMatch::EndsWith
                                }
                                "ENUMFUNCWITH" | "ENUMMACROWITH" | "ENUMVARWITH" => {
                                    NameMatch::Contains
                                }
                                _ => unreachable!("guarded name enumeration builtin"),
                            },
                            keyword,
                            output,
                        })));
                        return Ok(());
                    }
                    if name == "ENUMFILES" {
                        let mut arguments = self.call_arguments(true)?;
                        self.validate_builtin_arity(spec, arguments.len())?;
                        let output = if arguments.len() == 4 {
                            let output = arguments.pop().flatten().ok_or_else(|| {
                                Diagnostic::error(
                                    "E_ENUMFILES_OUTPUT",
                                    "ENUMFILES output cannot be omitted",
                                    self.span,
                                )
                            })?;
                            let [ExprOp::Load(variable)] = output.as_slice() else {
                                return Err(Diagnostic::error(
                                    "E_ENUMFILES_OUTPUT",
                                    "ENUMFILES output must be a string array variable",
                                    self.span,
                                ));
                            };
                            Some(VariableTarget {
                                variable: *variable,
                                indices: Vec::new(),
                            })
                        } else {
                            None
                        };
                        let mut arguments = arguments.into_iter();
                        let directory = arguments.next().flatten().ok_or_else(|| {
                            Diagnostic::error(
                                "E_ENUMFILES_DIRECTORY",
                                "ENUMFILES requires a directory",
                                self.span,
                            )
                        })?;
                        code.push(ExprOp::EnumerateFiles(Box::new(EnumerateFilesExpr {
                            directory,
                            pattern: arguments.next().flatten(),
                            recursive: arguments.next().flatten(),
                            output,
                        })));
                        return Ok(());
                    }
                    let arguments = if name == "ERDNAME" {
                        self.erd_name_arguments()?
                    } else {
                        let mut arguments = self.call_arguments(true)?;
                        let form = spec.forms.iter().find(|form| {
                            matches!(
                                form.kind,
                                crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                            ) && arguments.len() >= usize::from(form.min_arity)
                                && form
                                    .max_arity
                                    .is_none_or(|maximum| arguments.len() <= usize::from(maximum))
                        });
                        if arguments.last().is_some_and(Option::is_none)
                            && form
                                .and_then(|form| form.parameters.last())
                                .is_some_and(|parameter| parameter.variadic && !parameter.optional)
                        {
                            arguments.pop();
                        }
                        self.validate_builtin_arity(spec, arguments.len())?;
                        arguments
                            .into_iter()
                            .enumerate()
                            .map(|(index, argument)| {
                                argument.map_or_else(
                                    || self.omitted_builtin_argument(spec, form, index),
                                    Ok,
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()?
                    };
                    self.validate_builtin_arity(spec, arguments.len())?;
                    code.push(ExprOp::Builtin(Box::new(BuiltinExpr {
                        builtin: spec.id,
                        arguments,
                    })));
                    return Ok(());
                }
                if self.current == Token::Colon
                    && !(name == "RAND" && self.binding.compat_rand)
                    && let Some(spec) = self.builtin(&name)
                    && matches!(
                        spec.kind,
                        crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                    )
                {
                    let arguments = self.indices(None)?;
                    if name == "RAND" && !self.binding.compat_rand {
                        if arguments.is_empty() {
                            return Err(Diagnostic::error(
                                "E_RAND_ARGUMENT_OMITTED",
                                "RAND requires an explicit positive bound",
                                self.span,
                            ));
                        }
                        if matches!(
                            arguments.first().map(|index| index.as_slice()),
                            Some([ExprOp::Int(0)])
                        ) {
                            return Err(Diagnostic::error(
                                "E_RAND_ARGUMENT_ZERO",
                                "RAND bound cannot be zero",
                                self.span,
                            ));
                        }
                    }
                    self.validate_builtin_arity(spec, arguments.len())?;
                    code.push(ExprOp::Builtin(Box::new(BuiltinExpr {
                        builtin: spec.id,
                        arguments,
                    })));
                    return Ok(());
                }
                let known_variable = self
                    .aliases
                    .is_some_and(|aliases| aliases.contains_key(&name))
                    || (self.variable_layouts.is_none() && self.vars.id(&name).is_some())
                    || self
                        .variable_layouts
                        .is_some_and(|layouts| layouts.contains(self.vars.id(&name), &name))
                    || (self.binding.ignore_case || name == name.to_uppercase())
                        && crate::variable(&name).is_some();
                if !known_variable
                    && let Some(function) = self
                        .functions
                        .and_then(|functions| functions.get(&function_name))
                        .copied()
                {
                    code.push(ExprOp::Function(Box::new(FunctionExpr {
                        function,
                        arguments: Vec::new(),
                    })));
                    return Ok(());
                }
                let variable = self
                    .aliases
                    .and_then(|aliases| aliases.get(&name))
                    .copied()
                    .unwrap_or_else(|| self.vars.intern(name.clone()));
                let indices = if indexed {
                    self.indices(Some(variable))?
                } else {
                    Vec::new()
                };
                if name == "RAND" && !self.binding.compat_rand && !indexed {
                    return Err(Diagnostic::error(
                        "E_RAND_ARGUMENT_OMITTED",
                        "RAND requires an explicit positive bound",
                        self.span,
                    ));
                }
                code.push(if indices.is_empty() {
                    ExprOp::Load(variable)
                } else {
                    ExprOp::LoadIndexed(Box::new(IndexedExpr { variable, indices }))
                });
            }
            Token::Operator(operator) if matches!(operator.as_str(), "+" | "-" | "!" | "~") => {
                self.bump();
                if operator == "-"
                    && matches!(
                        &self.current,
                        Token::InvalidNumber(value) if value == "9223372036854775808"
                    )
                {
                    code.push(ExprOp::Int(i64::MIN));
                    self.bump();
                    return Ok(());
                }
                let operand_start = code.len();
                self.expression_mode(12, code, indexed)?;
                if operator == "+" {
                    if matches!(&code[operand_start..], [ExprOp::Int(_)]) {
                        return Ok(());
                    }
                    let variable = match &code[operand_start..] {
                        [ExprOp::Load(variable)] => Some(*variable),
                        [ExprOp::LoadIndexed(expression)] => Some(expression.variable),
                        _ => None,
                    };
                    if self.variable_layouts.is_some()
                        && variable
                            .and_then(|variable| self.variable_layout(variable))
                            .is_some_and(|(_, _, value_type)| value_type == ValueType::Integer)
                    {
                        return Ok(());
                    }
                }
                code.push(ExprOp::Unary(match operator.as_str() {
                    "+" => UnaryOp::Pos,
                    "-" => UnaryOp::Neg,
                    "~" => UnaryOp::BitNot,
                    _ => UnaryOp::Not,
                }));
            }
            _ => {
                return Err(Diagnostic::error(
                    "E_EXPR_VALUE",
                    "expected expression value",
                    self.span,
                ));
            }
        }
        Ok(())
    }

    fn bump(&mut self) {
        self.current = self.lexer.next();
    }

    fn tr_name_arguments(&mut self) -> Result<Vec<ExprCode>, Diagnostic> {
        let table = if let Token::Ident(value) = self.current.clone() {
            let name = self.normalize_identifier(&value);
            let next = self.lexer.clone().next();
            let variable = self
                .aliases
                .and_then(|aliases| aliases.get(&name))
                .copied()
                .unwrap_or_else(|| self.vars.intern(name.clone()));
            let value_type = self
                .variable_layout(variable)
                .map_or(ValueType::Integer, |(_, _, value_type)| value_type);
            if value_type == ValueType::Integer
                && matches!(next, Token::Comma | Token::RightParen | Token::Colon)
            {
                self.bump();
                self.discard_variable_indices(Some(variable), 0)?;
                smallvec::smallvec![ExprOp::String(self.strings.intern(name))]
            } else {
                let mut expression = ExprCode::new();
                self.expression(0, &mut expression)?;
                expression.shrink_to_fit();
                expression
            }
        } else {
            if matches!(self.current, Token::Comma | Token::RightParen) {
                return Err(Diagnostic::error(
                    "E_TR_NAME_ARGS",
                    "TR_NAME requires a table or variable and a key",
                    self.span,
                ));
            }
            let mut expression = ExprCode::new();
            self.expression(0, &mut expression)?;
            expression.shrink_to_fit();
            expression
        };
        if self.current != Token::Comma {
            return Err(Diagnostic::error(
                "E_TR_NAME_ARGS",
                "TR_NAME requires exactly two arguments",
                self.span,
            ));
        }
        self.bump();
        if matches!(self.current, Token::Comma | Token::RightParen) {
            return Err(Diagnostic::error(
                "E_TR_NAME_ARGS",
                "TR_NAME key cannot be omitted",
                self.span,
            ));
        }
        let mut key = ExprCode::new();
        self.expression(0, &mut key)?;
        key.shrink_to_fit();
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_TR_NAME_ARGS",
                "TR_NAME requires exactly two arguments",
                self.span,
            ));
        }
        self.bump();
        Ok(vec![table, key])
    }

    fn discard_variable_indices(
        &mut self,
        variable: Option<VariableId>,
        dimension_offset: usize,
    ) -> Result<(), Diagnostic> {
        let mut dimension = 0;
        while self.current == Token::Colon {
            self.bump();
            let previous = self.index_context;
            self.index_context = variable.map(|variable| (variable, dimension_offset + dimension));
            let mut ignored = ExprCode::new();
            self.expression_mode(11, &mut ignored, false)?;
            self.index_context = previous;
            dimension += 1;
        }
        Ok(())
    }

    fn call_arguments(&mut self, allow_omitted: bool) -> Result<Vec<Option<ExprCode>>, Diagnostic> {
        self.call_arguments_with_partial_character_array(allow_omitted, None)
    }

    fn call_arguments_with_partial_character_array(
        &mut self,
        allow_omitted: bool,
        partial_character_array_argument: Option<usize>,
    ) -> Result<Vec<Option<ExprCode>>, Diagnostic> {
        let mut arguments = Vec::new();
        if self.current != Token::RightParen {
            arguments.reserve_exact(1);
            loop {
                if self.current == Token::Comma {
                    if !allow_omitted {
                        return Err(Diagnostic::error(
                            "E_EXPR_CALL_ARG",
                            "builtin arguments cannot be omitted",
                            self.span,
                        ));
                    }
                    arguments.push(None);
                } else {
                    let mut argument = ExprCode::new();
                    let previous = self.partial_character_array_reference;
                    self.partial_character_array_reference =
                        partial_character_array_argument == Some(arguments.len());
                    let result = self.expression(0, &mut argument);
                    self.partial_character_array_reference = previous;
                    result?;
                    argument.shrink_to_fit();
                    arguments.push(Some(argument));
                }
                if self.current != Token::Comma {
                    break;
                }
                self.bump();
                if self.current == Token::RightParen {
                    if allow_omitted {
                        arguments.push(None);
                    }
                    break;
                }
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!(
                    "missing closing parenthesis in function call while parsing {}",
                    self.lexer.text
                ),
                self.span,
            ));
        }
        self.bump();
        arguments.shrink_to_fit();
        Ok(arguments)
    }

    fn reference_arguments(&mut self) -> Result<Vec<VariableId>, Diagnostic> {
        let mut arguments = Vec::new();
        if self.current != Token::RightParen {
            loop {
                let Token::Ident(name) = self.current.clone() else {
                    return Err(Diagnostic::error(
                        "E_EXPR_REF_ARG",
                        "expected an array variable reference",
                        self.span,
                    ));
                };
                let name = self.normalize_identifier(&name);
                let variable = self
                    .aliases
                    .and_then(|aliases| aliases.get(&name))
                    .copied()
                    .unwrap_or_else(|| self.vars.intern(name));
                arguments.push(variable);
                self.bump();
                self.discard_variable_indices(Some(variable), 0)?;
                if self.current != Token::Comma {
                    break;
                }
                self.bump();
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                "missing closing parenthesis in function call",
                self.span,
            ));
        }
        self.bump();
        Ok(arguments)
    }

    fn enumerate_name_arguments(
        &mut self,
        name: &str,
    ) -> Result<(ExprCode, Option<VariableTarget>), Diagnostic> {
        if self.current == Token::RightParen {
            return Err(Diagnostic::error(
                "E_ENUMNAME_ARGS",
                format!("{name} requires a keyword"),
                self.span,
            ));
        }
        let mut keyword = ExprCode::new();
        self.expression(0, &mut keyword)?;
        keyword.shrink_to_fit();
        let output = if self.current == Token::Comma {
            self.bump();
            let Token::Ident(variable_name) = self.current.clone() else {
                return Err(Diagnostic::error(
                    "E_ENUMNAME_OUTPUT",
                    format!("{name} output must be a string array variable"),
                    self.span,
                ));
            };
            let variable_name = self.normalize_identifier(&variable_name);
            let variable = self
                .aliases
                .and_then(|aliases| aliases.get(&variable_name))
                .copied()
                .unwrap_or_else(|| self.vars.intern(variable_name));
            self.bump();
            Some(VariableTarget {
                variable,
                indices: self.indices_from(Some(variable), 0)?,
            })
        } else {
            None
        };
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        Ok((keyword, output))
    }

    fn get_num_arguments(
        &mut self,
    ) -> Result<(VariableId, ExprCode, Option<ExprCode>), Diagnostic> {
        let Token::Ident(name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_GETNUM_VARIABLE",
                "GETNUM first argument must be a variable reference",
                self.span,
            ));
        };
        let name = self.normalize_identifier(&name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(name));
        self.bump();
        if self.current != Token::Comma {
            return Err(Diagnostic::error(
                "E_GETNUM_ARGS",
                "GETNUM requires a variable and key",
                self.span,
            ));
        }
        self.bump();
        let mut key = ExprCode::new();
        self.expression(0, &mut key)?;
        key.shrink_to_fit();
        let dimension = if self.current == Token::Comma {
            self.bump();
            if self.current == Token::RightParen {
                None
            } else {
                let mut value = ExprCode::new();
                self.expression(0, &mut value)?;
                value.shrink_to_fit();
                Some(value)
            }
        } else {
            None
        };
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                "missing closing parenthesis in GETNUM",
                self.span,
            ));
        }
        self.bump();
        Ok((variable, key, dimension))
    }

    fn array_multi_sort_ex_arguments(&mut self) -> Result<ParsedArrayMultiSortEx, Diagnostic> {
        let mut key = ExprCode::new();
        self.expression(0, &mut key)?;
        key.shrink_to_fit();
        let direct_key = key
            .iter()
            .rposition(|op| !matches!(op, ExprOp::Unary(UnaryOp::Pos)))
            .map_or(&key[..], |last| &key[..=last]);
        let key_variable = expression_variable_target(direct_key).map(|target| target.variable);
        if self.current != Token::Comma {
            return Err(Diagnostic::error(
                "E_ARRAYMSORTEX_ARGS",
                "ARRAYMSORTEX requires a key and array-name variable",
                self.span,
            ));
        }
        self.bump();
        let Token::Ident(name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_EXPR_REF_ARG",
                "ARRAYMSORTEX array-name list must be a variable reference",
                self.span,
            ));
        };
        let name = self.normalize_identifier(&name);
        let arrays = self
            .aliases
            .and_then(|aliases| aliases.get(&name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(name));
        self.bump();
        self.discard_variable_indices(Some(arrays), 0)?;

        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 2 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                "missing closing parenthesis in function call",
                self.span,
            ));
        }
        self.bump();
        let mut optional = optional.into_iter();
        Ok(ParsedArrayMultiSortEx {
            key,
            key_variable,
            arrays,
            ascending: optional.next().flatten(),
            fixed_length: optional.next().flatten(),
        })
    }

    fn array_aggregate_arguments(
        &mut self,
        name: &str,
    ) -> Result<(VariableTarget, Option<ExprCode>, Option<ExprCode>), Diagnostic> {
        let Token::Ident(variable_name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_ARRAY_AGGREGATE_TARGET",
                format!("{name} first argument must be an integer array variable"),
                self.span,
            ));
        };
        let variable_name = self.normalize_identifier(&variable_name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&variable_name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(variable_name));
        self.bump();
        let target = VariableTarget {
            variable,
            indices: self.indices_from(Some(variable), usize::from(name.contains("CARRAY")))?,
        };
        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 2 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        let mut optional = optional.into_iter();
        Ok((target, optional.next().flatten(), optional.next().flatten()))
    }

    fn string_join_arguments(&mut self, name: &str) -> Result<ParsedStringJoin, Diagnostic> {
        let Token::Ident(variable_name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_STRJOIN_TARGET",
                format!("{name} first argument must be an integer or string array variable"),
                self.span,
            ));
        };
        let variable_name = self.normalize_identifier(&variable_name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&variable_name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(variable_name));
        self.bump();
        let target = VariableTarget {
            variable,
            indices: self.indices_from(Some(variable), 0)?,
        };
        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 3 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        let mut optional = optional.into_iter();
        Ok(ParsedStringJoin {
            target,
            delimiter: optional.next().flatten(),
            start: optional.next().flatten(),
            count: optional.next().flatten(),
        })
    }

    fn array_count_arguments(&mut self, name: &str) -> Result<ParsedArrayCount, Diagnostic> {
        let Token::Ident(variable_name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_ARRAY_COUNT_TARGET",
                format!("{name} first argument must be an array variable"),
                self.span,
            ));
        };
        let variable_name = self.normalize_identifier(&variable_name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&variable_name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(variable_name));
        self.bump();
        let across_characters = name.starts_with('C') || name.contains("CARRAY");
        let target = VariableTarget {
            variable,
            indices: self.indices_from(Some(variable), usize::from(across_characters))?,
        };
        let required_values = if name.contains("INRANGE") { 2 } else { 1 };
        let mut values = Vec::with_capacity(required_values);
        for _ in 0..required_values {
            if self.current != Token::Comma {
                return Err(Diagnostic::error(
                    "E_ARRAY_COUNT_ARGS",
                    format!("{name} is missing a required comparison argument"),
                    self.span,
                ));
            }
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                return Err(Diagnostic::error(
                    "E_ARRAY_COUNT_ARGS",
                    format!("{name} comparison arguments cannot be omitted"),
                    self.span,
                ));
            }
            let mut value = ExprCode::new();
            self.expression(0, &mut value)?;
            value.shrink_to_fit();
            values.push(value);
        }
        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 2 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        let mut values = values.into_iter();
        let mut optional = optional.into_iter();
        Ok(ParsedArrayCount {
            target,
            value: values.next().expect("array count has a comparison value"),
            upper: values.next(),
            start: optional.next().flatten(),
            end: optional.next().flatten(),
        })
    }

    fn character_find_arguments(&mut self, name: &str) -> Result<ParsedCharacterFind, Diagnostic> {
        let Token::Ident(variable_name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_CHARACTER_FIND_TARGET",
                format!("{name} first argument must be a character variable"),
                self.span,
            ));
        };
        let variable_name = self.normalize_identifier(&variable_name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&variable_name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(variable_name));
        self.bump();
        let target = VariableTarget {
            variable,
            indices: self.indices_from(Some(variable), 1)?,
        };
        if self.current != Token::Comma {
            return Err(Diagnostic::error(
                "E_CHARACTER_FIND_ARGS",
                format!("{name} is missing its comparison value"),
                self.span,
            ));
        }
        self.bump();
        if matches!(self.current, Token::Comma | Token::RightParen) {
            return Err(Diagnostic::error(
                "E_CHARACTER_FIND_ARGS",
                format!("{name} comparison value cannot be omitted"),
                self.span,
            ));
        }
        let mut value = ExprCode::new();
        self.expression(0, &mut value)?;
        value.shrink_to_fit();
        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 2 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        let mut optional = optional.into_iter();
        Ok(ParsedCharacterFind {
            target,
            value,
            start: optional.next().flatten(),
            end: optional.next().flatten(),
        })
    }

    fn array_find_arguments(&mut self, name: &str) -> Result<ParsedArrayFind, Diagnostic> {
        let Token::Ident(variable_name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_ARRAY_FIND_TARGET",
                format!("{name} first argument must be a one-dimensional array variable"),
                self.span,
            ));
        };
        let variable_name = self.normalize_identifier(&variable_name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&variable_name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(variable_name));
        self.bump();
        let target = VariableTarget {
            variable,
            indices: self.indices(Some(variable))?,
        };
        if self.current != Token::Comma {
            return Err(Diagnostic::error(
                "E_ARRAY_FIND_ARGS",
                format!("{name} is missing its search value"),
                self.span,
            ));
        }
        self.bump();
        if matches!(self.current, Token::Comma | Token::RightParen) {
            return Err(Diagnostic::error(
                "E_ARRAY_FIND_ARGS",
                format!("{name} search value cannot be omitted"),
                self.span,
            ));
        }
        let mut value = ExprCode::new();
        self.expression(0, &mut value)?;
        value.shrink_to_fit();
        let mut optional = Vec::new();
        while self.current == Token::Comma && optional.len() < 3 {
            self.bump();
            if matches!(self.current, Token::Comma | Token::RightParen) {
                optional.push(None);
            } else {
                let mut argument = ExprCode::new();
                self.expression(0, &mut argument)?;
                argument.shrink_to_fit();
                optional.push(Some(argument));
            }
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                format!("missing closing parenthesis in {name}"),
                self.span,
            ));
        }
        self.bump();
        let mut optional = optional.into_iter();
        Ok(ParsedArrayFind {
            target,
            value,
            start: optional.next().flatten(),
            end: optional.next().flatten(),
            complete: optional.next().flatten(),
        })
    }

    fn validate_builtin_arity(
        &self,
        spec: &crate::BuiltinSpec,
        actual: usize,
    ) -> Result<(), Diagnostic> {
        if spec.signature_status != crate::BuiltinSignatureStatus::Documented {
            return Ok(());
        }
        let valid = spec.forms.iter().any(|form| {
            matches!(
                form.kind,
                crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
            ) && actual >= usize::from(form.min_arity)
                && form
                    .max_arity
                    .is_none_or(|maximum| actual <= usize::from(maximum))
        });
        if valid {
            return Ok(());
        }
        let expected = spec
            .forms
            .iter()
            .filter(|form| {
                matches!(
                    form.kind,
                    crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                )
            })
            .map(|form| match form.max_arity {
                Some(maximum) if maximum == form.min_arity => form.min_arity.to_string(),
                Some(maximum) => format!("{}..={maximum}", form.min_arity),
                None => format!("{} or more", form.min_arity),
            })
            .collect::<Vec<_>>()
            .join(" or ");
        Err(Diagnostic::error(
            "E_BUILTIN_ARITY",
            format!(
                "{} expects {expected} arguments, received {actual}",
                spec.name
            ),
            self.span,
        ))
    }

    fn omitted_builtin_argument(
        &mut self,
        spec: &crate::BuiltinSpec,
        form: Option<&crate::BuiltinFormSpec>,
        index: usize,
    ) -> Result<ExprCode, Diagnostic> {
        let parameter = form.and_then(|form| {
            form.parameters.get(index).or_else(|| {
                form.parameters
                    .last()
                    .filter(|parameter| parameter.variadic)
            })
        });
        let Some(parameter) = parameter else {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_ARG",
                format!("{} argument {} cannot be omitted", spec.name, index + 1),
                self.span,
            ));
        };
        if parameter.mode != crate::BuiltinParameterMode::Value {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_ARG",
                format!("{} argument {} cannot be omitted", spec.name, index + 1),
                self.span,
            ));
        }
        Ok(smallvec::smallvec![match parameter.value_type {
            crate::BuiltinValueType::String => ExprOp::String(self.strings.intern("")),
            _ => ExprOp::Int(0),
        }])
    }

    fn validate_builtin_implementation(&self, spec: &crate::BuiltinSpec) -> Result<(), Diagnostic> {
        let fault = match spec.implementation {
            crate::BuiltinImplementation::Unsupported => crate::FEATURE_FAULT_UNSUPPORTED,
            crate::BuiltinImplementation::Unimplemented => crate::FEATURE_FAULT_UNIMPLEMENTED,
            crate::BuiltinImplementation::Supported | crate::BuiltinImplementation::Partial => {
                return Ok(());
            }
        };
        Err(Diagnostic::error(
            fault.code,
            fault.message.replace("{name}", spec.name),
            self.span,
        ))
    }

    fn erd_name_arguments(&mut self) -> Result<Vec<ExprCode>, Diagnostic> {
        let Token::Ident(name) = self.current.clone() else {
            return Err(Diagnostic::error(
                "E_ERDNAME_VARIABLE",
                "ERDNAME first argument must be a variable",
                self.span,
            ));
        };
        let name = self.normalize_identifier(&name);
        let variable = self
            .aliases
            .and_then(|aliases| aliases.get(&name))
            .copied()
            .unwrap_or_else(|| self.vars.intern(name));
        self.bump();
        let mut arguments = vec![smallvec::smallvec![ExprOp::Int(i64::from(variable))]];
        while self.current == Token::Comma {
            self.bump();
            let mut argument = ExprCode::new();
            self.expression(0, &mut argument)?;
            argument.shrink_to_fit();
            arguments.push(argument);
        }
        if self.current != Token::RightParen {
            return Err(Diagnostic::error(
                "E_EXPR_CALL_PAREN",
                "missing closing parenthesis in ERDNAME",
                self.span,
            ));
        }
        self.bump();
        if !(2..=3).contains(&arguments.len()) {
            return Err(Diagnostic::error(
                "E_ERDNAME_ARGS",
                "ERDNAME requires a variable, index, and optional dimension",
                self.span,
            ));
        }
        arguments.shrink_to_fit();
        Ok(arguments)
    }

    fn indices(&mut self, variable: Option<VariableId>) -> Result<Vec<ExprCode>, Diagnostic> {
        self.indices_from(variable, 0)
    }

    fn indices_from(
        &mut self,
        variable: Option<VariableId>,
        dimension_offset: usize,
    ) -> Result<Vec<ExprCode>, Diagnostic> {
        let allow_partial_character_array_reference =
            dimension_offset == 0 && self.partial_character_array_reference;
        let mut indices = Vec::new();
        while self.current == Token::Colon {
            self.bump();
            if indices.is_empty() {
                indices.reserve_exact(1);
            }
            let mut index = ExprCode::new();
            let previous = self.index_context;
            self.index_context =
                variable.map(|variable| (variable, dimension_offset + indices.len()));
            let previous_reference_mode = self.partial_character_array_reference;
            self.partial_character_array_reference = false;
            let result = self.expression_mode(11, &mut index, false);
            self.partial_character_array_reference = previous_reference_mode;
            self.index_context = previous;
            result?;
            index.shrink_to_fit();
            indices.push(index);
        }
        let variable_name = variable.and_then(|variable| self.vars.get(variable));
        if variable_name == Some("RAND") && dimension_offset == 0 && !self.binding.compat_rand {
            if indices.is_empty() {
                return Err(Diagnostic::error(
                    "E_RAND_ARGUMENT_OMITTED",
                    "RAND requires an explicit positive bound",
                    self.span,
                ));
            }
            if matches!(
                indices.first().map(|index| index.as_slice()),
                Some([ExprOp::Int(0)])
            ) {
                return Err(Diagnostic::error(
                    "E_RAND_ARGUMENT_ZERO",
                    "RAND bound cannot be zero",
                    self.span,
                ));
            }
        }
        if dimension_offset == 0
            && let Some(variable) = variable
            && let Some((true, rank, _)) = self.variable_layout(variable)
        {
            let expected = rank + 1;
            if allow_partial_character_array_reference && indices.len() <= expected {
                indices.shrink_to_fit();
                return Ok(indices);
            }
            if indices.is_empty() {
                if rank <= 1 && !self.binding.system_no_target {
                    return Ok(indices);
                }
                return Ok(std::iter::once(smallvec::smallvec![ExprOp::Int(-1)])
                    .chain((0..rank).map(|_| smallvec::smallvec![ExprOp::Int(0)]))
                    .collect());
            }
            if indices.len() == expected
                || (rank == 1 && indices.len() == 1 && !self.binding.system_no_target)
            {
                if rank == 1
                    && indices.len() == 1
                    && !self.binding.system_no_target
                    && !allow_partial_character_array_reference
                {
                    let target = self.vars.intern_upper("TARGET");
                    let index = indices.pop().expect("one character array index");
                    indices.push(smallvec::smallvec![ExprOp::Load(target)]);
                    indices.push(index);
                    indices.shrink_to_fit();
                }
                return Ok(indices);
            }
            return Err(Diagnostic::error(
                "E_VARIABLE_INDEX_OMITTED",
                "character variable requires all character and array indices",
                self.span,
            ));
        }
        indices.shrink_to_fit();
        Ok(indices)
    }
}

fn expression_variable_target(code: &[ExprOp]) -> Option<VariableTarget> {
    match code {
        [ExprOp::Load(variable)] => Some(VariableTarget {
            variable: *variable,
            indices: Vec::new(),
        }),
        [ExprOp::LoadIndexed(expression)] => Some(VariableTarget {
            variable: expression.variable,
            indices: expression.indices.clone(),
        }),
        _ => None,
    }
}

fn binary(operator: &str) -> Option<(u8, BinaryOp)> {
    let spec = crate::operator(operator)?;
    let operation = match operator {
        "||" => BinaryOp::LogicalOr,
        "&&" => BinaryOp::LogicalAnd,
        "^^" => BinaryOp::LogicalXor,
        "!&" => BinaryOp::LogicalNand,
        "!|" => BinaryOp::LogicalNor,
        "|" => BinaryOp::BitOr,
        "^" => BinaryOp::BitXor,
        "&" => BinaryOp::BitAnd,
        "==" => BinaryOp::Equal,
        "!=" => BinaryOp::NotEqual,
        "<" => BinaryOp::Less,
        "<=" => BinaryOp::LessEqual,
        ">" => BinaryOp::Greater,
        ">=" => BinaryOp::GreaterEqual,
        "<<" => BinaryOp::ShiftLeft,
        ">>" => BinaryOp::ShiftRight,
        "+" => BinaryOp::Add,
        "-" => BinaryOp::Sub,
        "*" => BinaryOp::Mul,
        "/" => BinaryOp::Div,
        "%" => BinaryOp::Rem,
        _ => return None,
    };
    Some((spec.precedence, operation))
}

#[cfg(test)]
#[path = "../expr_tests.rs"]
mod tests;
