use super::{CallFrame, Vm};
use std::fmt::Write;

#[derive(Default, Clone)]
struct Cost {
    calls: u64,
    own: f64,
    total: f64,
}

#[derive(Default)]
pub(super) struct Profile {
    clock: Option<fn() -> f64>,
    start: f64,
    stack: Vec<Option<u32>>,
    costs: Vec<Cost>,
}

impl Profile {
    fn charge(&mut self, now: f64) {
        let elapsed = now - self.start;
        self.start = now;
        if elapsed <= 0.0 {
            return;
        }
        for id in self.stack.iter().flatten() {
            self.costs[*id as usize].total += elapsed;
        }
        if let Some(Some(id)) = self.stack.last() {
            self.costs[*id as usize].own += elapsed;
        }
    }

    fn sync_stack(&mut self, callers: &[CallFrame], current: Option<u32>) {
        self.stack.clear();
        self.stack.extend(callers.iter().map(|f| f.function));
        self.stack.push(current);
    }

    pub(super) fn switch(&mut self, callers: &[CallFrame], current: Option<u32>) {
        let Some(now) = self.clock else { return };
        self.charge(now());
        let entering = callers.len() + 1 >= self.stack.len();
        self.sync_stack(callers, current);
        if entering && let Some(id) = current {
            self.costs[id as usize].calls += 1;
        }
    }
}

impl Vm {
    pub fn run_profiled(&mut self, budget: u32, clock_ms: fn() -> f64) -> super::VmEvent {
        let p = &mut self.profile;
        p.costs
            .resize(self.program.functions.len(), Cost::default());
        p.sync_stack(&self.call_stack, self.current_function);
        p.clock = Some(clock_ms);
        p.start = clock_ms();
        let event = self.run(budget);
        self.profile.charge(clock_ms());
        self.profile.clock = None;
        event
    }

    pub fn take_profile(&mut self) -> String {
        let mut out = String::from("BRERA_PROFILE\tcalls\tself_ms\ttotal_ms\n");
        for (f, cost) in self.program.functions.iter().zip(&mut self.profile.costs) {
            if cost.calls > 0 || cost.total > 0.0 {
                let _ = writeln!(
                    out,
                    "{}\t{}\t{:.3}\t{:.3}",
                    f.name, cost.calls, cost.own, cost.total
                );
                *cost = Cost::default();
            }
        }
        out
    }
}
