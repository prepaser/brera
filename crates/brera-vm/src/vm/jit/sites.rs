use super::cost::{Cost, Sample};
use super::function::{Builder, CallPlan};
use super::*;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Site {
    Call(u32),
    Case { function: u32, target: u32 },
    Block(u32),
    Expression(u32),
    Loop(u32),
}

#[derive(Default)]
pub(in crate::vm) struct Sites {
    calls: Vec<u8>,
    cases: foldhash::HashMap<Site, u8>,
    pub(super) selectors: foldhash::HashMap<u32, usize>,
    blocks: Vec<u8>,
    pub(super) ready: foldhash::HashMap<Site, Compiled>,
    pub(in crate::vm) probe: Option<Probe>,
    pub(super) stats: Stats,
    #[cfg(feature = "vm-profile")]
    pub(super) rejected: HashMap<Site, u64>,
}

#[derive(Default)]
pub(super) struct Stats {
    pub attempts: u64,
    pub compiled: u64,
    pub failed: u64,
    pub fallbacks: u64,
    pub retired: u64,
    pub compile_ms: f64,
    unmeasured_ms: f64,
    pub loop_pairs: u64,
    #[cfg(feature = "vm-profile")]
    pub sparse_skips: u64,
    unrecovered_ms: f64,
}

pub(super) struct Compiled {
    pub plan: CallPlan,
    pub run: JsValue,
    misses: u8,
    cost: Cost,
    loop_sample: Option<LoopSample>,
}

struct LoopSample {
    iterations: u32,
    exited: bool,
    elapsed: f64,
    instructions: u32,
}

pub(in crate::vm) struct Probe {
    site: Site,
    depth: usize,
    start: f64,
    budget: u32,
    region: u64,
    end: Option<u32>,
    branch: Option<u32>,
    loop_sample: Option<LoopSample>,
    iterations: u32,
}

impl Sites {
    fn heat(&mut self, site: Site) -> &mut u8 {
        match site {
            Site::Case { .. } => self.cases.entry(site).or_default(),
            Site::Call(id) => &mut self.calls[id as usize],
            Site::Block(pc) | Site::Expression(pc) | Site::Loop(pc) => {
                &mut self.blocks[pc as usize]
            }
        }
    }

    pub(super) fn remove(&mut self, site: Site) {
        *self.heat(site) = DISABLED;
        if let Some(entry) = self.ready.remove(&site) {
            self.stats.retired += 1;
            entry.cost.add_cost(
                &mut self.stats.unrecovered_ms,
                &mut self.stats.unmeasured_ms,
            );
        }
    }

    pub(super) fn miss(&mut self, site: Site) -> bool {
        self.stats.fallbacks += 1;
        let entry = self.ready.get_mut(&site).unwrap();
        entry.misses += 1;
        if entry.misses < 16 {
            return false;
        }
        self.remove(site);
        true
    }

    pub(super) fn sample(
        &mut self,
        site: Site,
        depth: usize,
        budget: u32,
        data: &VmDataState,
    ) -> Sample {
        let entry = self.ready.get_mut(&site).unwrap();
        let is_loop = matches!(site, Site::Loop(_));
        if entry.plan.steps >= budget || is_loop && budget < entry.plan.steps * 3 {
            return Sample::Interpreter;
        }
        if !entry.plan.can_commit(data) {
            #[cfg(feature = "vm-profile")]
            {
                self.stats.sparse_skips += 1;
            }
            return Sample::Interpreter;
        }
        let sample = entry.cost.sample(is_loop);
        if matches!(sample, Sample::Interpreter) {
            let loop_sample = if matches!(site, Site::Loop(_)) {
                let Some(last) = entry.loop_sample.take() else {
                    return Sample::Untimed;
                };
                entry.cost.space_loop_probes(last.iterations);
                Some(last)
            } else {
                None
            };
            self.probe = Some(Probe {
                site,
                depth,
                start: now(),
                budget,
                region: entry.plan.region,
                end: entry.plan.end,
                branch: entry.plan.branch,
                loop_sample,
                iterations: 0,
            });
        }
        sample
    }

    pub(super) fn completed(
        &mut self,
        site: Site,
        mut sample: Sample,
        instructions: u32,
        iterations: u32,
        exited: bool,
    ) {
        let entry = self.ready.get_mut(&site).unwrap();
        entry.misses = 0;
        if let (Site::Loop(_), Sample::Timed(start)) = (site, sample) {
            entry.loop_sample = Some(LoopSample {
                iterations,
                exited,
                elapsed: now() - start,
                instructions,
            });
            sample = Sample::Untimed;
        }
        entry.cost.compiled(sample, instructions);
    }

    pub(super) fn costs(&self) -> (f64, f64) {
        let mut outstanding = self.stats.unrecovered_ms;
        let mut unmeasured = self.stats.unmeasured_ms;
        for entry in self.ready.values() {
            entry.cost.add_cost(&mut outstanding, &mut unmeasured);
        }
        (outstanding, unmeasured)
    }

    fn finish_probe(&mut self, remaining: u32) -> bool {
        let Some(probe) = self.probe.take() else {
            return false;
        };
        let Some(instructions) = probe.budget.checked_sub(remaining) else {
            return false;
        };
        if matches!(probe.site, Site::Loop(_)) && instructions < 3 {
            return false;
        }
        let Some(entry) = self.ready.get_mut(&probe.site) else {
            return false;
        };
        let paired = probe
            .loop_sample
            .map(|sample| (sample.elapsed, sample.instructions));
        let before = entry.cost.pairs();
        let retire = entry.cost.interpreted(probe.start, instructions, paired);
        if paired.is_some() && entry.cost.pairs() > before {
            self.stats.loop_pairs += 1;
        }
        if retire {
            self.remove(probe.site);
            return true;
        }
        false
    }

    pub(in crate::vm) fn returned(&mut self, depth: usize, remaining: u32) -> bool {
        let Some(probe) = &self.probe else {
            return false;
        };
        let returned = match probe.site {
            Site::Call(_) | Site::Case { .. } => probe.depth == depth,
            Site::Expression(_) => probe.depth == depth + 1,
            _ => false,
        };
        if !returned {
            return false;
        }
        if remaining == 0 {
            self.probe = None;
            return false;
        }
        self.finish_probe(remaining)
    }

    pub(in crate::vm) fn reached(&mut self, pc: u32, depth: usize, remaining: u32) -> bool {
        let Some(probe) = &mut self.probe else {
            return false;
        };
        if probe.depth != depth
            || matches!(
                probe.site,
                Site::Call(_) | Site::Case { .. } | Site::Expression(_)
            )
        {
            return false;
        }
        if let Site::Block(start) = probe.site {
            let offset = pc.wrapping_sub(start);
            if offset == 0 || offset >= function::region::WIDTH || probe.region & (1 << offset) == 0
            {
                return self.finish_probe(remaining);
            }
            return false;
        }
        if let Some(target) = &probe.loop_sample {
            let exited = probe.branch == Some(pc);
            if !exited && probe.end != Some(pc) {
                return false;
            }
            probe.iterations += 1;
            if exited || probe.iterations == target.iterations {
                if exited != target.exited || probe.iterations != target.iterations {
                    self.probe = None;
                    return false;
                }
                return self.finish_probe(remaining);
            }
            return false;
        }
        if probe.end == Some(pc) || probe.branch == Some(pc) {
            return self.finish_probe(remaining);
        }
        false
    }
}

impl Cache {
    pub(super) fn available(
        &mut self,
        program: &Program,
        metadata: &RuntimeMetadata,
        site: Site,
    ) -> bool {
        let full = self.sites.ready.len() >= MAX_KERNELS;
        match site {
            Site::Call(_) if self.sites.calls.is_empty() => {
                self.sites.calls.resize(program.functions.len(), 0)
            }
            Site::Block(_) | Site::Expression(_) | Site::Loop(_)
                if self.sites.blocks.is_empty() =>
            {
                self.sites.blocks.resize(program.code.len(), 0)
            }
            _ => {}
        }
        let hits = self.sites.heat(site);
        if *hits == DISABLED {
            #[cfg(feature = "vm-profile")]
            if let Some(visits) = self.sites.rejected.get_mut(&site) {
                *visits += 1;
            }
            return false;
        }
        if *hits == HOT {
            return true;
        }
        if full && *hits == HOT - 1 {
            return false;
        }
        *hits += 1;
        if *hits < HOT {
            return false;
        }
        *hits = DISABLED;
        self.compile_site(program, metadata, site)
    }

    #[cold]
    fn compile_site(&mut self, program: &Program, metadata: &RuntimeMetadata, site: Site) -> bool {
        let pc = match site {
            Site::Call(id) | Site::Case { function: id, .. } => {
                program.functions[id as usize].entry
            }
            Site::Block(pc) | Site::Expression(pc) | Site::Loop(pc) => pc,
        };
        self.sites.stats.attempts += 1;
        let started = now();
        let mut builder = Builder::new(program, metadata);
        let bytes = match site {
            Site::Call(id) => builder.build(id),
            Site::Case { function, target } => {
                builder.selected = Some(target);
                builder.build(function)
            }
            Site::Expression(pc) => builder.expression(pc),
            Site::Block(start) => builder
                .block(start, start.saturating_add(function::region::WIDTH))
                .or_else(|| {
                    let end = builder.plan.end?;
                    builder = Builder::new(program, metadata);
                    builder.block(start, end)
                }),
            Site::Loop(pc) => builder.counted_loop(pc).or_else(|| {
                let mut prefix = Builder::new(program, metadata);
                let bytes = prefix.counted_prefix(pc)?;
                builder = prefix;
                Some(bytes)
            }),
        };
        #[cfg(feature = "vm-profile")]
        {
            let label = site.label(program);
            let reason = if bytes.is_some() {
                "eligible"
            } else {
                builder.reason
            };
            let location = if bytes.is_none() {
                builder.failed_pc.unwrap_or(pc)
            } else {
                pc
            };
            self.decisions
                .push(format!("{label}\t{reason}\tpc={location}"));
        }
        let Some(run) =
            bytes.and_then(|bytes| compile(&bytes).inspect_err(|_| self.failures += 1).ok())
        else {
            if let Site::Call(id) = site
                && let Some(index) = builder.selector
            {
                self.sites.selectors.insert(id, index);
            }
            self.sites.stats.failed += 1;
            #[cfg(feature = "vm-profile")]
            self.sites.rejected.insert(site, 1);
            let elapsed = now() - started;
            self.sites.stats.compile_ms += elapsed;
            self.sites.stats.unrecovered_ms += elapsed;
            return false;
        };
        // Cold paths through a larger compiled region should not compile all its suffixes.
        let end = match site {
            Site::Call(id) => program.functions[id as usize].end,
            Site::Case { .. } => pc,
            Site::Block(_) => builder.plan.end.unwrap(),
            Site::Expression(pc) => pc + 1,
            Site::Loop(_) => builder.plan.branch.unwrap(),
        };
        if let Some(region) = self.sites.blocks.get_mut(pc as usize..end as usize) {
            for heat in region {
                if *heat < HOT {
                    *heat = 0;
                }
            }
        }
        *self.sites.heat(site) = HOT;
        builder.plan.collect_sparse_writes(metadata);
        let elapsed = now() - started;
        self.sites.stats.compiled += 1;
        self.sites.stats.compile_ms += elapsed;
        self.sites.ready.insert(
            site,
            Compiled {
                plan: builder.plan,
                run,
                misses: 0,
                cost: Cost::new(elapsed),
                loop_sample: None,
            },
        );
        true
    }
}
