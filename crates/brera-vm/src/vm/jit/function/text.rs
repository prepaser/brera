use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(super) enum Text {
    Param(usize),
    Literal(u32),
    Cell(Slot),
}

type Args<'a> = &'a [Option<PreparedCallArgument>];

impl Text {
    pub(super) fn get<'a>(self, vm: &'a Vm, args: Args<'a>) -> Option<Cow<'a, EraString>> {
        let value = match self {
            Self::Literal(id) => {
                return Some(Cow::Owned(EraString::from(vm.dynamic_strings.get(id)?)));
            }
            Self::Param(i) => match args.get(i)?.as_ref()? {
                PreparedCallArgument::Value(v) => v,
                _ => return None,
            },
            Self::Cell(slot) => vm.plain_value_at(slot.id, slot.index.as_slice())?,
        };
        match value {
            Value::Text(text) => Some(Cow::Borrowed(text)),
            _ => None,
        }
    }
}

impl CallPlan {
    pub(super) fn result(&self, vm: &Vm, args: Args<'_>, word: i64) -> Option<Value> {
        if self.text_results.is_empty() {
            return Some(Value::Int(word));
        }
        let mut parts = self.text_results.get(word as usize)?.iter();
        let Some(first) = parts.next() else {
            return Some(Value::Text(EraString::new()));
        };
        let mut result = first.get(vm, args)?.into_owned();
        for part in parts {
            result = result.concat_owned(part.get(vm, args)?.into_owned());
        }
        Some(Value::Text(result))
    }
}

impl Builder<'_> {
    fn text_slot(&self, id: VariableId, indices: &[ExprCode], write: bool) -> Option<Slot> {
        if !self.stable(id) || self.program.translations.has_name_tables() {
            return None;
        }
        Slot::typed(self.program, id, indices, write, ValueType::String)
    }

    pub(super) fn text_param(
        &mut self,
        fun: &brera_core::Function,
        target: &VariableTarget,
        index: usize,
    ) -> Option<()> {
        let slot = self.text_slot(target.variable, &target.indices, true)?;
        if !fun.local_variables.contains(&slot.id)
            || self.plan.text_params.iter().any(|&(s, _)| s == slot)
        {
            return None;
        }
        self.plan.text_params.push((slot, index));
        Some(())
    }

    pub(super) fn text(&self, op: &ExprOp) -> Option<Text> {
        let slot = match op {
            ExprOp::String(id) => return Some(Text::Literal(*id)),
            ExprOp::Load(id) => self.text_slot(*id, &[], false)?,
            ExprOp::LoadIndexed(x) => self.text_slot(x.variable, &x.indices, false)?,
            _ => return None,
        };
        Some(
            self.plan
                .text_params
                .iter()
                .find_map(|&(s, i)| (s == slot).then_some(Text::Param(i)))
                .unwrap_or(Text::Cell(slot)),
        )
    }

    pub(super) fn return_text(&mut self, code: &[ExprOp], f: &mut Function) -> Option<()> {
        self.ops_left = self.ops_left.checked_sub(code.len())?;
        let mut parts = Vec::new();
        let mut depth = 0;
        for op in code {
            if matches!(op, ExprOp::Binary(BinaryOp::Add)) {
                if depth < 2 {
                    return None;
                }
                depth -= 1;
            } else {
                parts.push(self.text(op)?);
                depth += 1;
            }
        }
        if depth > 1 {
            return None;
        }
        f.instructions()
            .i64_const(self.plan.text_results.len() as i64);
        self.plan.text_results.push(parts);
        Some(())
    }
}
