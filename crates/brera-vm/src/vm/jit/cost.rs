// Sampling uses VM instructions as the common unit for calls, blocks and loops.
// Samples that span a scheduler yield or host operation must be cancelled by the caller.
#[derive(Clone, Copy)]
pub(super) enum Sample {
    Interpreter,
    Timed(f64),
    Untimed,
}

#[cfg(not(test))]
use super::now as clock;

#[cfg(test)]
thread_local! {
    static CLOCK: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

#[cfg(test)]
fn clock() -> f64 {
    CLOCK.get()
}

#[derive(Default)]
struct Measurements {
    elapsed: f64,
    instructions: u64,
    samples: u32,
}

impl Measurements {
    fn valid(elapsed: f64, instructions: u32) -> bool {
        instructions != 0 && (0.0..=32.0).contains(&elapsed)
    }

    fn add(&mut self, elapsed: f64, instructions: u32) {
        if !Self::valid(elapsed, instructions) {
            return;
        }
        self.elapsed += elapsed;
        self.instructions = self.instructions.saturating_add(u64::from(instructions));
        self.samples = self.samples.saturating_add(1);
    }
}

#[derive(Default)]
pub(super) struct Cost {
    compile: f64,
    visits: u8,
    compiled_instructions: u64,
    interpreter: Measurements,
    compiled: Measurements,
    cooldown: u32,
    interpreter_total: Measurements,
    compiled_total: Measurements,
}

impl Cost {
    pub(super) fn new(compile: f64) -> Self {
        Self {
            compile,
            ..Self::default()
        }
    }

    // Interpreting a whole batch makes frequent probes expensive on long scans.
    pub(super) fn space_loop_probes(&mut self, iterations: u32) {
        self.cooldown = iterations.saturating_sub(16);
    }

    pub(super) fn sample(&mut self, is_loop: bool) -> Sample {
        if self.cooldown != 0 {
            self.cooldown -= 1;
            return Sample::Untimed;
        }
        // Rotate both samples through every input phase. Loop probes need a prior timed batch.
        let position = self.visits % 16;
        let phase = if is_loop {
            0
        } else {
            (self.visits / 16 * 5) % 16
        };
        self.visits = self.visits.wrapping_add(1);
        if position == phase {
            Sample::Timed(clock())
        } else if position == 15 - phase {
            Sample::Interpreter
        } else {
            Sample::Untimed
        }
    }

    pub(super) fn compiled(&mut self, sample: Sample, instructions: u32) {
        self.compiled_instructions = self
            .compiled_instructions
            .saturating_add(u64::from(instructions));
        if let Sample::Timed(start) = sample {
            let elapsed = clock() - start;
            self.compiled_timing(elapsed, instructions);
        }
    }

    fn compiled_timing(&mut self, elapsed: f64, instructions: u32) {
        self.compiled.add(elapsed, instructions);
        self.compiled_total.add(elapsed, instructions);
    }

    pub(super) fn interpreted(
        &mut self,
        start: f64,
        instructions: u32,
        paired: Option<(f64, u32)>,
    ) -> bool {
        let elapsed = clock() - start;
        if !Measurements::valid(elapsed, instructions)
            || paired.is_some_and(|(time, steps)| !Measurements::valid(time, steps))
        {
            return false;
        }
        if let Some((time, steps)) = paired {
            self.compiled_timing(time, steps);
        }
        self.interpreter.add(elapsed, instructions);
        self.interpreter_total.add(elapsed, instructions);
        self.retire()
    }

    fn retire(&mut self) -> bool {
        let vm = &self.interpreter;
        let jit = &self.compiled;
        if vm.samples < 128 || jit.samples < 128 {
            return false;
        }
        if vm.elapsed + jit.elapsed < 4.0 && vm.samples < 2048 {
            return false;
        }
        let vm_per_instruction = vm.elapsed / vm.instructions as f64;
        let jit_per_instruction = jit.elapsed / jit.instructions as f64;
        let retire = jit_per_instruction > vm_per_instruction * 1.25 && jit.elapsed > 2.0;
        self.interpreter = Measurements::default();
        self.compiled = Measurements::default();
        self.cooldown = 16_384;
        retire
    }

    pub(super) fn pairs(&self) -> u32 {
        self.interpreter_total
            .samples
            .min(self.compiled_total.samples)
    }

    pub(super) fn add_cost(&self, outstanding: &mut f64, unmeasured: &mut f64) {
        let vm = &self.interpreter_total;
        let jit = &self.compiled_total;
        if self.pairs() == 0 {
            *unmeasured += self.compile;
            return;
        }
        let saving = vm.elapsed / vm.instructions as f64 - jit.elapsed / jit.instructions as f64;
        *outstanding +=
            (self.compile - saving.max(0.0) * self.compiled_instructions as f64).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_branches_keep_fast_sites_and_retire_slow_ones() {
        for slow in [false, true] {
            for phase in 0..16 {
                let mut cost = Cost::new(1.0);
                let mut retired = false;
                for visit in 0..40_000 {
                    let (steps, vm, jit) = if visit % 16 == phase {
                        (20, 0.030, 0.022)
                    } else {
                        (4, 0.002, 0.001)
                    };
                    match cost.sample(false) {
                        sample @ Sample::Timed(start) => {
                            CLOCK.set(start + if slow { vm * 2.0 } else { jit });
                            cost.compiled(sample, steps);
                        }
                        Sample::Interpreter => {
                            let start = clock();
                            CLOCK.set(start + vm);
                            if cost.interpreted(start, steps, None) {
                                retired = true;
                                break;
                            }
                        }
                        Sample::Untimed => {}
                    }
                }
                assert!(cost.pairs() > 0);
                assert_eq!(retired, slow);
                let (mut outstanding, mut unmeasured) = (0.0, 0.0);
                cost.add_cost(&mut outstanding, &mut unmeasured);
                assert_eq!(unmeasured, 0.0);
                assert_eq!(outstanding, if slow { 1.0 } else { 0.0 });
            }
        }
    }

    #[test]
    fn loop_samples_wait_for_the_next_pair_after_a_large_batch() {
        let mut cost = Cost::new(1.0);
        assert!(matches!(cost.sample(true), Sample::Timed(_)));
        for _ in 0..14 {
            assert!(matches!(cost.sample(true), Sample::Untimed));
        }
        assert!(matches!(cost.sample(true), Sample::Interpreter));
        cost.space_loop_probes(512);
        for _ in 0..496 {
            assert!(matches!(cost.sample(true), Sample::Untimed));
        }
        assert!(matches!(cost.sample(true), Sample::Timed(_)));
    }
}
