use super::*;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Skips {
    pub defaults: u64,
    pub rows: u64,
}

#[derive(Default)]
pub(super) struct Timings {
    runs: u64,
    instructions: u64,
    first: Option<f64>,
    prepare: f64,
    execute: f64,
    writeback: f64,
}

impl Timings {
    pub(super) fn record(&mut self, start: f64, prepared: f64, ran: f64, steps: u32) {
        let end = now();
        self.first.get_or_insert(end - start);
        self.runs += 1;
        self.instructions += u64::from(steps);
        self.prepare += prepared - start;
        self.execute += ran - prepared;
        self.writeback += end - ran;
    }
}

impl Cache {
    pub(super) fn report_profile(&mut self, program: &Program) {
        let Skips { defaults, rows } = std::mem::take(&mut self.skips);
        let sparse = std::mem::take(&mut self.sites.stats.sparse_skips);
        if defaults + rows + sparse > 0 {
            log(&format!(
                "BRERA_JIT_SKIPS defaults={defaults} sparse={sparse} rows={rows}"
            ));
        }
        if !self.decisions.is_empty() {
            log(&format!("BRERA_JIT_PROFILE\n{}", self.decisions.join("\n")));
            self.decisions.clear();
        }
        if self.timings.is_empty() && self.sites.rejected.is_empty() {
            return;
        }
        let mut output = String::new();
        for (&site, n) in &mut self.sites.rejected {
            if *n > 0 {
                let _ = writeln!(output, "rejected\t{}\t{n}", site.label(program));
                *n = 0;
            }
        }
        for (&site, t) in &mut self.timings {
            if t.runs == 0 {
                continue;
            }
            let first = t.first.map(|v| format!("{v:.3}")).unwrap_or_default();
            let _ = writeln!(
                output,
                "running\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}",
                site.label(program),
                t.runs,
                t.instructions,
                first,
                t.prepare,
                t.execute,
                t.writeback
            );
            *t = Timings {
                first: t.first,
                ..Default::default()
            };
        }
        if !output.is_empty() {
            log(&format!(
                "BRERA_JIT_SITES\tstate\tsite\tvisits\tsteps\tfirst_ms\tprepare_ms\trun_ms\twriteback_ms\n{output}"
            ));
        }
    }
}

impl Site {
    pub(super) fn label(self, program: &Program) -> String {
        match self {
            Site::Case { function, target } => format!(
                "fn={} case={target}",
                program.functions[function as usize].name
            ),
            Site::Call(id) => format!("fn={}", program.functions[id as usize].name),
            Site::Expression(pc) => format!("expression={pc}"),
            Site::Block(pc) => format!("block={pc}"),
            Site::Loop(pc) => format!("loop={pc}"),
        }
    }
}
