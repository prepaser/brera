use crate::{
    AssignmentCommand, Compiler, Diagnostic, ExprOp, Instruction, Span, builtin_id, split_arguments,
};

use super::syntax::split_assignment;

impl Compiler {
    pub(super) fn compile_set(
        &mut self,
        variable: u32,
        value: &str,
        span: Span,
        code: &mut super::CodeBuffer,
    ) {
        if let Some(value) = self.expr(value.trim(), span) {
            code.push(Instruction::Set(std::sync::Arc::new(
                crate::SetInstruction {
                    target: super::scalar_target(variable),
                    value,
                    span,
                },
            )));
        }
    }

    pub(super) fn compile_assignment_command(
        &mut self,
        spec: AssignmentCommand,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        match spec {
            AssignmentCommand::Set | AssignmentCommand::Add => {
                let add = spec == AssignmentCommand::Add;
                if let Some(builtin) = crate::builtin(if add { "ADD" } else { "SET" }) {
                    self.builtin_usage.insert(builtin.id);
                }
                let assignment = if add {
                    crate::argument::first_separator(argument).map(|index| {
                        (
                            &argument[..index],
                            &argument[index + 1..],
                            Some(crate::BinaryOp::Add),
                        )
                    })
                } else {
                    split_assignment(argument)
                };
                let Some((name, value, operation)) = assignment else {
                    self.diagnostics.push(Diagnostic::error(
                        "E_ASSIGN",
                        "assignment requires a variable and value",
                        span,
                    ));
                    return;
                };
                self.compile_assignment_parts(name, value, operation, span, code);
            }
            AssignmentCommand::Power => {
                if arguments.len() != 3 {
                    self.diagnostics.push(Diagnostic::error(
                        "E_POWER_ARGS",
                        "POWER requires a target, base, and exponent",
                        span,
                    ));
                    return;
                }
                let Some(target) = self.target(&arguments[0], span) else {
                    return;
                };
                let Some(base) = self.expr(&arguments[1], span) else {
                    return;
                };
                let Some(exponent) = self.expr(&arguments[2], span) else {
                    return;
                };
                code.push(Instruction::Set(std::sync::Arc::new(
                    crate::SetInstruction {
                        target,
                        value: smallvec::smallvec![ExprOp::Builtin(Box::new(crate::BuiltinExpr {
                            builtin: builtin_id::POWER,
                            arguments: vec![base, exponent],
                        }))],
                        span,
                    },
                )));
            }
        }
    }

    pub(super) fn compile_assignment_parts(
        &mut self,
        name: &str,
        value: &str,
        operation: Option<crate::BinaryOp>,
        span: Span,
        code: &mut super::CodeBuffer,
    ) {
        let name = name.trim();
        let (name, string_expression) = if let Some(name) = name.strip_suffix('\'') {
            (name.trim_end(), true)
        } else if let Some(name) = name.strip_suffix(',') {
            (name.trim_end(), false)
        } else {
            (name, false)
        };
        let Some(target) = self.target(name, span) else {
            return;
        };
        let value_type =
            self.variables
                .get(target.variable)
                .map_or(crate::ValueType::Integer, |name| {
                    self.declaration_layouts
                        .get(name)
                        .map(|layout| layout.as_ref().clone())
                        .or_else(|| {
                            (self.project_config.runtime_flag("IgnoreCase")
                                || name == name.to_uppercase())
                            .then(|| crate::variable(name))
                            .flatten()
                            .map(crate::VariableLayout::from)
                        })
                        .map_or(crate::ValueType::Integer, |layout| layout.value_type)
                });
        if string_expression && value_type != crate::ValueType::String {
            self.diagnostics.push(Diagnostic::error(
                "E_ASSIGN_STRING_TARGET",
                "'= requires a string variable",
                span,
            ));
            return;
        }
        if value_type == crate::ValueType::String
            && operation.is_none()
            && !string_expression
            && self.project_config.runtime_flag("SystemIgnoreStringSet")
        {
            self.diagnostics.push(Diagnostic::error(
                "E_STRING_SET_DISABLED",
                "plain assignment to string variables is disabled",
                span,
            ));
            return;
        }
        let form = value_type == crate::ValueType::String
            && !string_expression
            && operation.is_none()
            && !string_assignment_expression(value);
        let source_len = value.len();
        let value = match self.source_macros.expand_value(value, form, span) {
            Ok(value) => value,
            Err(error) => {
                self.diagnostics.push(error);
                return;
            }
        };
        if let Err(error) =
            self.account_expanded_source(value.len().saturating_sub(source_len), span)
        {
            self.diagnostics.push(error);
            return;
        }
        let value = value.as_ref();
        if !self.project_config.runtime_flag("SystemAllowFullSpace")
            && (value_type != crate::ValueType::String || string_expression || operation.is_some())
            && crate::source::contains_unquoted_fullwidth_space(value)
        {
            self.diagnostics.push(Diagnostic::error(
                "E_FULLWIDTH_SPACE",
                "full-width spaces are disabled by SystemAllowFullSpace",
                span,
            ));
            return;
        }
        let mut values = if operation.is_none()
            && (value_type == crate::ValueType::Integer || string_expression)
        {
            split_arguments(value)
        } else {
            vec![value]
        };
        if values.len() > 1 && values.last().is_some_and(|value| value.trim().is_empty()) {
            values.pop();
            self.record_compile_approximation(
                "SET",
                "translator-trailing-expression-separator",
                span,
            );
            self.diagnostics.push(Diagnostic::warning(
                "W_COMPAT_TRAILING_EXPRESSION_SEPARATOR",
                "discarded a trailing assignment separator",
                span,
            ));
        }
        if values.len() > 1 {
            let values = values
                .into_iter()
                .map(|value| self.assignment_value(value, value_type, string_expression, span))
                .collect::<Option<Vec<_>>>();
            if let Some(values) = values {
                code.push(Instruction::SetMany(Box::new(crate::SetManyInstruction {
                    target,
                    values,
                    span,
                })));
            }
            return;
        }
        let value = self.assignment_value(
            values.first().copied().unwrap_or(value),
            value_type,
            string_expression || operation.is_some(),
            span,
        );
        if let Some(value) = value {
            code.push(if let Some(operation) = operation {
                if value_type == crate::ValueType::Integer
                    && !target.indices.is_empty()
                    && let Some(delta) = self.constant_add_delta(&value, operation)
                {
                    Instruction::Add(Box::new(crate::AddInstruction {
                        target,
                        value: smallvec::smallvec![ExprOp::Int(delta)],
                        span,
                    }))
                } else {
                    Instruction::Update(Box::new(crate::UpdateInstruction {
                        target,
                        value,
                        operation,
                        span,
                    }))
                }
            } else {
                Instruction::Set(std::sync::Arc::new(crate::SetInstruction {
                    target,
                    value,
                    span,
                }))
            });
        }
    }

    fn constant_add_delta(
        &self,
        value: &crate::ExprCode,
        operation: crate::BinaryOp,
    ) -> Option<i64> {
        if !matches!(operation, crate::BinaryOp::Add | crate::BinaryOp::Sub) {
            return None;
        }
        if !pure_integer_literal(value) {
            return None;
        }
        let super::declaration::DeclarationValue::Integer(value) =
            self.fold_declaration_initializer(value).ok()??
        else {
            return None;
        };
        Some(if operation == crate::BinaryOp::Sub {
            value.wrapping_neg()
        } else {
            value
        })
    }

    fn assignment_value(
        &mut self,
        value: &str,
        value_type: crate::ValueType,
        expression: bool,
        span: Span,
    ) -> Option<crate::ExprCode> {
        let value = if value_type == crate::ValueType::String && !expression {
            value.trim_matches([' ', '\t'])
        } else {
            value.trim()
        };
        if value.is_empty() && value_type == crate::ValueType::String {
            return Some(smallvec::smallvec![crate::ExprOp::String(
                self.strings.intern("")
            )]);
        }
        if expression {
            return self.expr(value, span);
        }
        if value_type == crate::ValueType::String {
            if string_assignment_expression(value) {
                self.expr(value, span)
            } else {
                self.form(value, span)
            }
        } else {
            self.expr(value, span)
        }
    }
}

fn pure_integer_literal(code: &crate::ExprCode) -> bool {
    code.iter().all(|operation| match operation {
        ExprOp::Int(_) | ExprOp::Unary(_) | ExprOp::Binary(_) => true,
        ExprOp::LogicalAnd(right)
        | ExprOp::LogicalOr(right)
        | ExprOp::LogicalNand(right)
        | ExprOp::LogicalNor(right) => pure_integer_literal(right),
        ExprOp::Ternary(expression) => {
            pure_integer_literal(&expression.yes) && pure_integer_literal(&expression.no)
        }
        ExprOp::BinaryRightFirst(expression) => pure_integer_literal(&expression.left),
        _ => false,
    })
}

fn string_assignment_expression(value: &str) -> bool {
    let value = value.trim_matches([' ', '\t']);
    complete_quoted_literal(value)
        || value
            .split_once('(')
            .filter(|(_, arguments)| arguments.trim_end().ends_with(')'))
            .and_then(|(name, _)| crate::builtin(&name.trim().to_uppercase()))
            .is_some_and(|builtin| {
                builtin.forms.iter().any(|form| {
                    form.returns == crate::BuiltinValueType::String
                        && matches!(
                            form.kind,
                            crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
                        )
                })
            })
}

fn complete_quoted_literal(value: &str) -> bool {
    let mut chars = value.char_indices();
    let Some((_, delimiter @ ('"' | '\''))) = chars.next() else {
        return false;
    };
    let mut escaped = false;
    for (index, current) in chars {
        if escaped {
            escaped = false;
        } else if current == '\\' {
            escaped = true;
        } else if current == delimiter {
            return value[index + current.len_utf8()..].trim().is_empty();
        }
    }
    false
}
