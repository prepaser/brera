use crate::{Compiler, Diagnostic, FunctionId, Instruction, NameMap, Span, SystemPhase};

impl Compiler {
    pub(super) fn compile_begin(
        &mut self,
        spec: crate::commands::flow::BeginSpec,
        command: &str,
        argument: &str,
        functions: &NameMap<String, FunctionId>,
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        self.intern_phase_variables(spec.phase);
        if let Some(function) = functions.get(spec.function) {
            code.push(Instruction::Begin {
                function: *function,
                phase: spec.phase,
                force: spec.force,
                span,
            });
        } else if spec.phase == SystemPhase::Title {
            code.push(Instruction::DefaultTitle {
                force: spec.force,
                span,
            });
        } else {
            self.diagnostics.push(Diagnostic::error(
                "E_BEGIN_TARGET",
                format!("{command} {argument} requires @{}", spec.function),
                span,
            ));
        }
    }

    fn intern_phase_variables(&mut self, phase: SystemPhase) {
        let names: &[&str] = match phase {
            SystemPhase::Train => &[
                "RESULT",
                "ASSIPLAY",
                "PREVCOM",
                "NEXTCOM",
                "SELECTCOM",
                "TFLAG",
                "TSTR",
                "GOTJUEL",
                "TEQUIP",
                "EX",
                "STAIN",
                "PALAM",
                "SOURCE",
                "TCVAR",
                "UP",
                "DOWN",
                "LOSEBASE",
                "DOWNBASE",
                "CUP",
                "CDOWN",
                "NOWEX",
            ],
            SystemPhase::Shop => &[
                "RESULT",
                "MONEY",
                "ITEM",
                "ITEMSALES",
                "ITEMPRICE",
                "BOUGHT",
            ],
            SystemPhase::Ablup => &["RESULT"],
            _ => &[],
        };
        for name in names {
            self.variables.intern_upper(name);
        }
    }
}
