use super::*;

#[derive(Default)]
pub(super) struct Trace(Option<usize>);

impl Trace {
    pub(super) fn split(&mut self) {
        self.0 = None;
    }

    pub(super) fn step(
        &mut self,
        builder: &mut Builder<'_>,
        pc: u32,
        f: &mut Function,
        straight: bool,
    ) -> Option<usize> {
        let counter = builder.step_group(pc, f, if straight { self.0 } else { None })?;
        self.0 = straight.then_some(counter);
        Some(counter)
    }
}
