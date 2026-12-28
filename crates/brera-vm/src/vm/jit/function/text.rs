use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Text {
    Param(usize),
    Literal(u32),
    Cell(Slot),
}

type Args<'a> = &'a [Option<PreparedCallArgument>];

impl Text {
    pub(super) fn get<'a>(self, vm: &'a Vm, args: Args<'a>) -> Option<Cow<'a, EraString>> {
        match self {
            Self::Literal(id) => Some(Cow::Owned(EraString::from(vm.dynamic_strings.get(id)?))),
            _ => Some(Cow::Borrowed(self.stored(vm, args)?)),
        }
    }

    pub(super) fn utf8<'a>(self, vm: &'a Vm, args: Args<'a>) -> Option<&'a str> {
        match self {
            Self::Literal(id) => vm.dynamic_strings.get(id),
            _ => self.stored(vm, args)?.as_str(),
        }
    }

    fn stored<'a>(self, vm: &'a Vm, args: Args<'a>) -> Option<&'a EraString> {
        let value = match self {
            Self::Literal(_) => return None,
            Self::Param(i) => match args.get(i)?.as_ref()? {
                PreparedCallArgument::Value(v) => v,
                _ => return None,
            },
            Self::Cell(slot) => vm.plain_value_at(slot.id, slot.index.as_slice())?,
        };
        match value {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }
}

pub(super) enum TextResult {
    Parts(Vec<Text>),
    Integer,
}

impl CallPlan {
    pub(super) fn result(&self, vm: &Vm, args: Args<'_>, words: &[i64]) -> Option<Value> {
        let word = words[RESULT];
        if self.text_results.is_empty() {
            return Some(Value::Int(word));
        }
        let TextResult::Parts(parts) = self.text_results.get(word as usize)? else {
            return crate::pure_builtin::evaluate(
                builtin_id::TOSTR,
                &[Value::Int(words[FORMATTED])],
            )
            .ok()?;
        };
        let mut parts = parts.iter();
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
        entry: usize,
        text: Text,
    ) -> Option<()> {
        let slot = self.text_slot(target.variable, &target.indices, true)?;
        if !fun.local_variables.contains(&slot.id)
            || self.plan.text_params.iter().any(|&(_, s, _)| s == slot)
            || self.text_reads.contains(&slot)
            || self
                .plan
                .inputs
                .iter()
                .any(|input| matches!(input, Input::Indexed{id,..} if *id==slot.id))
            || self
                .plan
                .counted
                .as_ref()
                .is_some_and(|l| l.conflicts(slot))
        {
            return None;
        }
        self.plan.text_params.push((entry, slot, text));
        Some(())
    }

    pub(super) fn text(&mut self, op: &ExprOp) -> Option<Text> {
        let slot = match op {
            ExprOp::String(id) => return Some(Text::Literal(*id)),
            ExprOp::Load(id) => self.text_slot(*id, &[], false)?,
            ExprOp::LoadIndexed(x) => self.text_slot(x.variable, &x.indices, false)?,
            _ => return None,
        };
        if let Some(&(_, _, text)) = self.plan.text_params.iter().find(|(_, s, _)| *s == slot) {
            let current = self.program.function(*self.path.last()?)?;
            return current.local_variables.contains(&slot.id).then_some(text);
        }
        self.text_reads.push(slot);
        Some(Text::Cell(slot))
    }

    pub(super) fn return_text(&mut self, code: &[ExprOp], f: &mut Function) -> Option<()> {
        self.ops_left = self.ops_left.checked_sub(code.len())?;
        if let [ExprOp::Function(call)] = code {
            return self.call(call, ValueType::String, f);
        }
        if let [ExprOp::Builtin(call)] = code
            && call.builtin == builtin_id::TOSTR
            && let [arg] = call.arguments.as_slice()
        {
            f.instructions().local_get(0);
            self.expr(arg, f)?;
            f.instructions()
                .i64_store(address(FORMATTED))
                .i64_const(self.plan.text_results.len() as i64);
            self.plan.builtins.push((self.current_step, call.builtin));
            self.plan.text_results.push(TextResult::Integer);
            return Some(());
        }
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
        self.plan.text_results.push(TextResult::Parts(parts));
        Some(())
    }
}

impl Builder<'_> {
    pub(super) fn selected_dispatch(
        &mut self,
        fun: &brera_core::Function,
        kind: Entry,
    ) -> Option<(u32, u32)> {
        let pc = fun.entry + 1;
        let Instruction::SetInternal {
            variable, value, ..
        } = self.program.code.get(fun.entry as usize)?
        else {
            return None;
        };
        let Instruction::SelectDispatch(dispatch) = self.program.code.get(pc as usize)? else {
            return None;
        };
        if *variable != dispatch.variable || dispatch.strings.is_empty() {
            return None;
        }
        let slot = match value.as_slice() {
            [ExprOp::Load(id)] => self.text_slot(*id, &[], false)?,
            [ExprOp::LoadIndexed(x)] => self.text_slot(x.variable, &x.indices, false)?,
            _ => return None,
        };
        let &(_, _, source) = self.plan.text_params.iter().find(|(_, s, _)| *s == slot)?;
        let target = match source {
            Text::Literal(id) => {
                let selected = self.program.strings.get(id as usize)?;
                dispatch
                    .strings
                    .binary_search_by(|case| {
                        self.program.strings[case.value as usize].cmp(selected)
                    })
                    .ok()
                    .map_or(dispatch.fallback, |i| dispatch.strings[i].target)
            }
            Text::Param(index) if matches!(kind, Entry::Root) => {
                self.selector = Some(index);
                self.selected?
            }
            _ => return None,
        };
        Some((pc, target))
    }
}
