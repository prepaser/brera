use super::*;

// Locals 1..=8 belong to builtin and branch lowering.
pub(super) const FIRST_LOCAL: u32 = 9;
pub(super) const LOCALS: u32 = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Term {
    Constant(i64),
    Cell(Slot),
    Binary(BinaryOp, usize, usize),
}

impl Builder<'_> {
    // Number only expressions without calls or writes. Values are local to this expression.
    fn terms(&self, code: &ExprCode) -> Option<(SmallVec<[Term; 12]>, usize)> {
        let mut terms = SmallVec::<[Term; 12]>::new();
        let mut stack = SmallVec::<[usize; 8]>::new();
        let mut reused = false;
        for op in code {
            let term = match op {
                ExprOp::Int(value) => Term::Constant(*value),
                ExprOp::Load(id) => self.term(self.slot(*id, &[])?),
                ExprOp::LoadIndexed(x) => self.term(self.slot(x.variable, &x.indices)?),
                ExprOp::Binary(op) => {
                    let right = stack.pop()?;
                    let left = stack.pop()?;
                    match (terms[left], terms[right]) {
                        (Term::Constant(a), Term::Constant(b)) => {
                            reused = true;
                            Term::Constant(Vm::integer_operation(*op, a, b).ok()?)
                        }
                        _ => Term::Binary(*op, left, right),
                    }
                }
                _ => return None,
            };
            let id = if let Some(id) = terms.iter().position(|&v| v == term) {
                reused |= !matches!(term, Term::Constant(_));
                id
            } else {
                terms.push(term);
                terms.len() - 1
            };
            stack.push(id);
        }
        if !reused || stack.len() != 1 {
            return None;
        }
        Some((terms, stack[0]))
    }

    pub(super) fn integer_terms(&mut self, code: &ExprCode, f: &mut Function) -> Option<bool> {
        let Some((terms, result)) = self.terms(code) else {
            return Some(false);
        };
        for (id, term) in terms.into_iter().enumerate() {
            match term {
                Term::Constant(n) => {
                    f.instructions().i64_const(n);
                }
                Term::Cell(slot) => load(f, self.cell(slot)?),
                Term::Binary(op, a, b) => {
                    f.instructions()
                        .local_get(FIRST_LOCAL + a as u32)
                        .local_get(FIRST_LOCAL + b as u32);
                    arithmetic(&ExprOp::Binary(op), f)?;
                }
            }
            if id == result {
                return Some(true);
            }
            f.instructions().local_set(FIRST_LOCAL + id as u32);
        }
        None
    }

    fn term(&self, slot: Slot) -> Term {
        if let Some((_, Index::Fixed(value))) = self.indices.iter().find(|(s, _)| *s == slot) {
            Term::Constant(*value)
        } else {
            Term::Cell(slot)
        }
    }
}
