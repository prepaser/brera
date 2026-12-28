// Sampling uses VM instructions as the common unit for calls, blocks and loops.
// Samples that span a scheduler yield or host operation must be cancelled by the caller.
#[derive(Clone, Copy)]
pub(super) enum Sample {
    Interpreter,
    Timed(f64),
    Untimed,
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
    visits: u64,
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

    pub(super) fn sample(&mut self) -> Sample {
        if self.cooldown != 0 {
            self.cooldown -= 1;
            return Sample::Untimed;
        }
        self.visits = self.visits.saturating_add(1);
        match self.visits % 16 {
            0 => Sample::Interpreter,
            1 => Sample::Timed(super::now()),
            _ => Sample::Untimed,
        }
    }

    pub(super) fn compiled(&mut self, sample: Sample, instructions: u32) {
        self.compiled_instructions = self
            .compiled_instructions
            .saturating_add(u64::from(instructions));
        if let Sample::Timed(start) = sample {
            let elapsed = super::now() - start;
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
        let elapsed = super::now() - start;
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

    pub(super) fn compile_cost(&self) -> f64 {
        self.compile
    }

    // None means there is no measurable saving yet.
    pub(super) fn remaining_compile_cost(&self) -> Option<f64> {
        let vm = &self.interpreter_total;
        let jit = &self.compiled_total;
        if vm.instructions == 0 || jit.instructions == 0 {
            return None;
        }
        let saving = vm.elapsed / vm.instructions as f64 - jit.elapsed / jit.instructions as f64;
        if saving <= 0.0 {
            return None;
        }
        Some((self.compile - saving * self.compiled_instructions as f64).max(0.0))
    }
}
