use crate::{Compiler, Diagnostic, FunctionId, Instruction, NameMap, Span};

use super::{
    control_flow::{ControlFlowState, TryCallBlock},
    syntax::{split_formed_call, split_static_call},
};

pub(super) struct FunctionCallContext<'a> {
    pub(super) argument: &'a str,
    pub(super) command: &'a str,
    pub(super) functions: &'a NameMap<String, FunctionId>,
    pub(super) return_types: &'a [Option<crate::ValueType>],
    pub(super) span: Span,
}

impl Compiler {
    pub(super) fn compile_function_call(
        &mut self,
        spec: crate::commands::flow::CallSpec,
        context: FunctionCallContext<'_>,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
    ) -> bool {
        if spec.dynamic {
            return self.compile_dynamic_function_call(spec, context, state, code);
        }

        let (source_name, args) = split_static_call(context.argument);
        let name = self.project_config.function_name_key(&source_name);
        if let Some(function) = context.functions.get(&name) {
            let expression_function = context
                .return_types
                .get(*function as usize)
                .copied()
                .flatten()
                .is_some();
            if spec.expression_only && !expression_function {
                self.diagnostics.push(Diagnostic::error(
                    "E_CALLF_TARGET",
                    format!("{name} is not an expression function"),
                    context.span,
                ));
                return false;
            }
            if !spec.expression_only && expression_function {
                self.diagnostics.push(Diagnostic::error(
                    "E_CALL_TARGET_KIND",
                    format!("{name} requires CALLF"),
                    context.span,
                ));
                return false;
            }
            let arguments: Vec<Option<crate::ExprCode>> = args
                .iter()
                .map(|argument| {
                    (!argument.is_empty())
                        .then(|| self.expr(argument, context.span))
                        .flatten()
                })
                .collect();
            code.push(Instruction::Call {
                function: *function,
                arguments: arguments.into(),
                tail: spec.tail,
                span: context.span,
            });
            if spec.catches_missing {
                state.try_stack.push(TryCallBlock {
                    missing_jump: None,
                    success_jump: None,
                    span: context.span,
                });
            }
        } else if spec.catches_missing {
            let instruction = code.len();
            code.push(Instruction::Jump {
                target: u32::MAX,
                span: context.span,
            });
            state.try_stack.push(TryCallBlock {
                missing_jump: Some(instruction),
                success_jump: None,
                span: context.span,
            });
        } else if !spec.optional {
            self.diagnostics.push(Diagnostic::warning(
                "W_CALL_TARGET",
                format!("function {name} is not defined and will fault if called"),
                context.span,
            ));
            code.push(Instruction::DynamicCall(Box::new(
                crate::DynamicCallInstruction {
                    name: smallvec::smallvec![crate::ExprOp::String(self.strings.intern(name))],
                    arguments: args
                        .iter()
                        .map(|argument| {
                            (!argument.is_empty())
                                .then(|| self.expr(argument, context.span))
                                .flatten()
                        })
                        .collect(),
                    tail: spec.tail,
                    optional: false,
                    expression_only: spec.expression_only,
                    missing_target: None,
                    span: context.span,
                },
            )));
        }
        true
    }

    fn compile_dynamic_function_call(
        &mut self,
        spec: crate::commands::flow::CallSpec,
        context: FunctionCallContext<'_>,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
    ) -> bool {
        let (name, args) = split_formed_call(context.argument);
        if name.is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "E_CALLFORM_ARGS",
                format!("{} requires a formed function name", context.command),
                context.span,
            ));
            return false;
        }
        let Some(name) = self.form(name, context.span) else {
            return false;
        };
        let arguments = args
            .iter()
            .map(|argument| {
                (!argument.is_empty())
                    .then(|| self.expr(argument, context.span))
                    .flatten()
            })
            .collect();
        code.push(Instruction::DynamicCall(Box::new(
            crate::DynamicCallInstruction {
                name,
                arguments,
                tail: spec.tail,
                optional: spec.optional,
                expression_only: spec.expression_only,
                missing_target: spec.catches_missing.then_some(u32::MAX),
                span: context.span,
            },
        )));
        if spec.catches_missing {
            state.try_stack.push(TryCallBlock {
                missing_jump: Some(code.len() - 1),
                success_jump: None,
                span: context.span,
            });
        }
        true
    }
}
