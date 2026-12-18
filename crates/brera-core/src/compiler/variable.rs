use crate::{Compiler, Diagnostic, ExprCode, Instruction, Span, ValueType};

use super::syntax::{split_unquoted_once, static_factor};

impl Compiler {
    pub(super) fn compile_variable_command(
        &mut self,
        spec: crate::commands::variable_command::VariableCommand,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            crate::commands::variable_command::VariableCommand::Times => {
                self.compile_times(argument, arguments, code, span)
            }
            crate::commands::variable_command::VariableCommand::Set { character: false } => {
                self.compile_varset(arguments, code, span)
            }
            crate::commands::variable_command::VariableCommand::Set { character: true } => {
                self.compile_cvarset(arguments, code, span)
            }
            crate::commands::variable_command::VariableCommand::Size => {
                self.compile_varsize(argument, code, span)
            }
            crate::commands::variable_command::VariableCommand::Dynamic { value_type } => {
                self.compile_dynamic_declaration(command, argument, value_type, code, span)
            }
        }
    }

    fn compile_times(
        &mut self,
        _argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let normalized = legacy_times_arguments(arguments);
        if normalized.is_some() {
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_TIMES_WHITESPACE_SEPARATOR",
                "accepted a TIMES factor separated from its target by whitespace",
                span,
            ));
            self.record_compile_approximation(
                "TIMES",
                "translator-times-whitespace-separator",
                span,
            );
        }
        let arguments = normalized.as_deref().unwrap_or(arguments);
        if arguments.len() != 2 {
            self.diagnostics.push(Diagnostic::error(
                "E_TIMES_ARGS",
                "TIMES requires a variable and decimal factor",
                span,
            ));
            return;
        }
        let Some(target) = self.target(&arguments[0], span) else {
            return;
        };
        match static_factor(&arguments[1]) {
            Some(factor) => code.push(Instruction::Times(Box::new(crate::TimesInstruction {
                target,
                numerator: smallvec::smallvec![crate::ExprOp::Int(0)],
                denominator: 1,
                static_factor: Some(factor.to_bits()),
                span,
            }))),
            None => match dynamic_ratio(&arguments[1]) {
                Some((numerator, denominator)) => {
                    let Some(numerator) = self.expr(numerator, span) else {
                        return;
                    };
                    self.diagnostics.push(Diagnostic::warning(
                        "W_COMPAT_DYNAMIC_TIMES_RATIO",
                        "accepted dynamic TIMES ratio using compatibility rule dynamic-times-ratio",
                        span,
                    ));
                    self.record_compile_approximation(
                        "TIMES",
                        "patched-runtime-dynamic-times-ratio",
                        span,
                    );
                    code.push(Instruction::Times(Box::new(crate::TimesInstruction {
                        target,
                        numerator,
                        denominator,
                        static_factor: None,
                        span,
                    })));
                }
                None => self.diagnostics.push(Diagnostic::error(
                    "E_TIMES_FACTOR",
                    "TIMES factor must be a finite decimal literal or expression divided by a positive integer literal",
                    span,
                )),
            },
        }
    }

    fn compile_varset(&mut self, arguments: &[String], code: &mut super::CodeBuffer, span: Span) {
        if !(1..=4).contains(&arguments.len()) || arguments[0].is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_VARSET_ARGS",
                "VARSET requires variable, optional value, start, and end",
                span,
            ));
            return;
        }
        let Some(target) = self.target(&arguments[0], span) else {
            return;
        };
        let Ok([value, start, end]) = self.optional_expressions(arguments, 1, span) else {
            return;
        };
        code.push(Instruction::VarSet(Box::new(crate::VarSetInstruction {
            target,
            value,
            start,
            end,
            span,
        })));
    }

    fn compile_cvarset(&mut self, arguments: &[String], code: &mut super::CodeBuffer, span: Span) {
        if !(1..=5).contains(&arguments.len()) || arguments[0].is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_CVARSET_ARGS",
                "CVARSET requires a character variable and up to four arguments",
                span,
            ));
            return;
        }
        let variable = match self.target(&arguments[0], span) {
            Some(target) if target.indices.is_empty() => target.variable,
            Some(_) => {
                self.diagnostics.push(Diagnostic::error(
                    "E_CVARSET_TARGET",
                    "CVARSET requires an unindexed character variable",
                    span,
                ));
                return;
            }
            None => return,
        };
        let index = match self.optional_expression(arguments, 1, span) {
            Ok(Some(index)) => index,
            Ok(None) => smallvec::smallvec![crate::ExprOp::Int(0)],
            Err(()) => return,
        };
        let Ok([value, start, end]) = self.optional_expressions(arguments, 2, span) else {
            return;
        };
        code.push(Instruction::CharacterVarSet(Box::new(
            crate::CharacterVarSetInstruction {
                variable,
                index,
                value,
                start,
                end,
                span,
            },
        )));
    }

    fn optional_expressions(
        &mut self,
        arguments: &[String],
        start: usize,
        span: Span,
    ) -> Result<[Option<ExprCode>; 3], ()> {
        Ok([
            self.optional_expression(arguments, start, span)?,
            self.optional_expression(arguments, start + 1, span)?,
            self.optional_expression(arguments, start + 2, span)?,
        ])
    }

    fn optional_expression(
        &mut self,
        arguments: &[String],
        index: usize,
        span: Span,
    ) -> Result<Option<ExprCode>, ()> {
        let Some(value) = arguments.get(index).filter(|value| !value.is_empty()) else {
            return Ok(None);
        };
        self.expr(value, span).map(Some).ok_or(())
    }

    fn compile_varsize(&mut self, argument: &str, code: &mut super::CodeBuffer, span: Span) {
        let name = self.variable_name_key(argument);
        if name.is_empty()
            || name.contains(|value: char| !(value.is_alphanumeric() || value == '_'))
        {
            self.diagnostics.push(Diagnostic::error(
                "E_VARSIZE_ARGUMENT",
                "VARSIZE requires one unindexed variable name",
                span,
            ));
            return;
        }
        let variable = self
            .aliases
            .get(&name)
            .copied()
            .or_else(|| self.variables.id(&name));
        match variable {
            Some(variable)
                if self.variables.get(variable).is_some_and(|variable_name| {
                    self.declaration_layouts.get(variable_name).map_or_else(
                        || {
                            (self.project_config.runtime_flag("IgnoreCase")
                                || variable_name == variable_name.to_uppercase())
                                && crate::variable(variable_name).is_some_and(|spec| {
                                    spec.computed == crate::ComputedVariable::Random
                                })
                        },
                        |layout| layout.computed == crate::ComputedVariable::Random,
                    )
                }) =>
            {
                self.diagnostics.push(Diagnostic::error(
                    "E_VARSIZE_ARRAY",
                    "VARSIZE cannot query the RAND pseudo variable",
                    span,
                ));
            }
            Some(variable) => code.push(Instruction::VariableSize { variable, span }),
            None => self.diagnostics.push(Diagnostic::error(
                "E_VARSIZE_VARIABLE",
                format!("VARSIZE variable does not exist: {name}"),
                span,
            )),
        }
    }

    fn compile_dynamic_declaration(
        &mut self,
        command: &str,
        argument: &str,
        value_type: ValueType,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let (left, right) = split_unquoted_once(argument, '=')
            .map_or((argument, None), |(left, right)| {
                (left.trim(), Some(right.trim()))
            });
        let parts = crate::split_arguments(left);
        let name = parts
            .first()
            .map(|value| self.variable_name_key(value))
            .unwrap_or_default();
        let valid_dimensions = parts
            .iter()
            .skip(1)
            .all(|value| value.trim().parse::<u32>().is_ok_and(|value| value > 0));
        let Some(&variable) = self.aliases.get(&name) else {
            self.diagnostics.push(Diagnostic::error(
                "E_DYNAMIC_DECLARATION",
                format!("{command} requires a valid local variable name"),
                span,
            ));
            return;
        };
        let Some(layout) = self.declaration_layouts.get(
            self.variables
                .get(variable)
                .expect("dynamic local variable is interned"),
        ) else {
            return;
        };
        if !layout.dynamic || !valid_dimensions {
            self.diagnostics.push(Diagnostic::error(
                "E_DYNAMIC_DECLARATION",
                format!("{command} requires positive literal array dimensions"),
                span,
            ));
            return;
        }
        let value = if parts.len() > 1 {
            None
        } else if let Some(right) = right {
            if value_type == ValueType::String
                && !(right.len() >= 2 && right.starts_with('"') && right.ends_with('"'))
            {
                self.diagnostics.push(Diagnostic::error(
                    "E_DYNAMIC_STRING_INITIALIZER",
                    "VARS initializer must be a quoted string literal",
                    span,
                ));
                return;
            }
            let Some(value) = self.expr(right, span) else {
                return;
            };
            Some(value)
        } else {
            None
        };
        code.push(Instruction::DeclareDynamic {
            variable,
            value: value.map(Box::new),
            span,
        });
    }
}

fn dynamic_ratio(value: &str) -> Option<(&str, i64)> {
    let (numerator, denominator) = super::syntax::split_unquoted_once(value, '/')?;
    let numerator = numerator.trim();
    let denominator = denominator.trim().parse::<i64>().ok()?;
    (!numerator.is_empty() && denominator > 0).then_some((numerator, denominator))
}

fn legacy_times_arguments(arguments: &[String]) -> Option<Vec<String>> {
    if arguments.len() < 2 || static_factor(arguments.last()?).is_some() {
        return None;
    }
    let tail = arguments.last()?.trim();
    let split = tail.rfind(char::is_whitespace)?;
    let (last_index, factor) = tail.split_at(split);
    let last_index = last_index.trim();
    let factor = factor.trim();
    static_factor(factor)?;
    if last_index.is_empty() || last_index.chars().any(char::is_whitespace) {
        return None;
    }
    let mut parts = arguments[..arguments.len() - 1]
        .iter()
        .map(|part| part.trim())
        .collect::<Vec<_>>();
    parts.push(last_index);
    if parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let target = parts.join(":");
    Some(vec![target, factor.to_owned()])
}
