use crate::{Compiler, Diagnostic, Instruction, Span};

use super::control_flow::{ControlFlowState, patch_jump, patch_try_missing};

pub(super) enum CatchBoundary {
    Catch,
    End,
}

impl Compiler {
    pub(super) fn compile_function_catch(
        &mut self,
        boundary: CatchBoundary,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        if matches!(boundary, CatchBoundary::End) {
            return self.compile_end_catch(state, code, span);
        }

        let Some(block) = state.try_stack.last_mut() else {
            self.diagnostics.push(Diagnostic::error(
                "E_CATCH",
                "CATCH has no matching TRYC command",
                span,
            ));
            return false;
        };
        if block.success_jump.is_some() {
            self.diagnostics.push(Diagnostic::error(
                "E_CATCH_DUPLICATE",
                "TRYC block has more than one CATCH",
                span,
            ));
            return false;
        }
        let success_jump = code.len();
        code.push(Instruction::Jump {
            target: u32::MAX,
            span,
        });
        let catch_target = code.len() as u32;
        if let Some(index) = block.missing_jump {
            patch_try_missing(code, index, catch_target);
        }
        block.success_jump = Some(success_jump);
        true
    }

    fn compile_end_catch(
        &mut self,
        state: &mut ControlFlowState,
        code: &mut super::CodeBuffer,
        span: Span,
    ) -> bool {
        let Some(block) = state.try_stack.pop() else {
            self.diagnostics.push(Diagnostic::error(
                "E_ENDCATCH",
                "ENDCATCH has no matching TRYC command",
                span,
            ));
            return false;
        };
        let Some(success_jump) = block.success_jump else {
            self.diagnostics.push(Diagnostic::error(
                "E_CATCH_MISSING",
                "TRYC block has no CATCH",
                block.span,
            ));
            return false;
        };
        let target = code.len() as u32;
        patch_jump(code, success_jump, target);
        true
    }
}
