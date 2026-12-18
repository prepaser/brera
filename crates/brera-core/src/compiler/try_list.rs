use crate::{Compiler, Diagnostic};

use super::{control_flow::TryListCandidate, syntax::split_formed_call};

pub(super) struct CompiledTryList {
    pub(super) candidates: Vec<TryListCandidate>,
    pub(super) end: Option<usize>,
}

impl Compiler {
    pub(super) fn collect_try_list(
        &mut self,
        lines: &[crate::hir::HirLine],
        start: usize,
        kind: crate::commands::flow::TryListKind,
        command: &str,
    ) -> CompiledTryList {
        let mut candidates = Vec::new();
        for (offset, line) in lines[start..].iter().enumerate() {
            self.record_builtin(line.builtin);
            match line.command_kind {
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::TryListItem) => {
                    let (name, args) = split_formed_call(&line.argument);
                    if name.is_empty() {
                        self.diagnostics.push(Diagnostic::error(
                            "E_TRYLIST_FUNC",
                            "FUNC requires a formed target name",
                            line.span,
                        ));
                        continue;
                    }
                    if kind == crate::commands::flow::TryListKind::Goto && !args.is_empty() {
                        self.diagnostics.push(Diagnostic::error(
                            "E_TRYLIST_GOTO_ARGS",
                            "FUNC inside TRYGOTOLIST cannot have arguments",
                            line.span,
                        ));
                        continue;
                    }
                    let Some(name) = self.form(name, line.span) else {
                        continue;
                    };
                    let arguments = args
                        .iter()
                        .map(|argument| {
                            (!argument.is_empty())
                                .then(|| self.expr(argument, line.span))
                                .flatten()
                        })
                        .collect();
                    candidates.push(TryListCandidate {
                        name,
                        arguments,
                        span: line.span,
                    });
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::TryListEnd) => {
                    return CompiledTryList {
                        candidates,
                        end: Some(start + offset + 1),
                    };
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::TryList(_)) => {
                    self.diagnostics.push(Diagnostic::error(
                        "E_TRYLIST_NESTED",
                        "TRYLIST blocks cannot be nested",
                        line.span,
                    ));
                }
                _ => self.diagnostics.push(Diagnostic::error(
                    "E_TRYLIST_BODY",
                    format!("{} is not valid inside {command}", line.command),
                    line.span,
                )),
            }
        }
        CompiledTryList {
            candidates,
            end: None,
        }
    }
}
