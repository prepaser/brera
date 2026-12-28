use super::function::{Builder, CallPlan};
use super::*;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Site {
    Call(u32),
    Block(u32),
}

#[derive(Default)]
pub(in crate::vm) struct Sites {
    calls: Vec<u8>,
    blocks: Vec<u8>,
    pub(super) ready: HashMap<Site, Compiled>,
    pub(in crate::vm) probe: Option<Probe>,
}

pub(super) struct Compiled {
    pub plan: CallPlan,
    pub run: JsValue,
    misses: u8,
    cost: Cost,
}

pub(in crate::vm) struct Probe {
    site: Site,
    depth: usize,
    start: f64,
}

pub(super) enum Sample {
    Interpreter,
    Timed(f64),
    Untimed,
}

#[derive(Default)]
struct Cost {
    visits: u32,
    vm: f64,
    compiled: f64,
    samples: u32,
    done: bool,
}

impl Sites {
    fn heat(&mut self, site: Site) -> (&mut Vec<u8>, usize) {
        match site {
            Site::Call(id) => (&mut self.calls, id as usize),
            Site::Block(pc) => (&mut self.blocks, pc as usize),
        }
    }

    pub(super) fn remove(&mut self, site: Site) {
        let (heat, id) = self.heat(site);
        heat[id] = DISABLED;
        self.ready.remove(&site);
    }

    pub(super) fn miss(&mut self, site: Site) -> bool {
        let entry = self.ready.get_mut(&site).unwrap();
        entry.misses += 1;
        if entry.misses < 16 {
            return false;
        }
        self.remove(site);
        true
    }

    pub(super) fn sample(&mut self, site: Site, depth: usize, arity: usize, budget: u32) -> Sample {
        let entry = self.ready.get_mut(&site).unwrap();
        if entry.plan.arity != arity || entry.plan.steps >= budget {
            return Sample::Interpreter;
        }
        let cost = &mut entry.cost;
        if cost.done || self.probe.is_some() {
            return Sample::Untimed;
        }
        cost.visits += 1;
        match cost.visits % 8 {
            0 => {
                self.probe = Some(Probe {
                    site,
                    depth,
                    start: now(),
                });
                Sample::Interpreter
            }
            1 => Sample::Timed(now()),
            _ => Sample::Untimed,
        }
    }

    pub(super) fn timed(&mut self, site: Site, start: f64) {
        let elapsed = now() - start;
        let cost = &mut self.ready.get_mut(&site).unwrap().cost;
        cost.compiled += elapsed.min(0.25);
    }

    pub(in crate::vm) fn returned(&mut self, depth: usize) -> bool {
        let Some(probe) = &self.probe else {
            return false;
        };
        if probe.depth != depth {
            return false;
        }
        let probe = self.probe.take().unwrap();
        let Some(entry) = self.ready.get_mut(&probe.site) else {
            return false;
        };
        let cost = &mut entry.cost;
        cost.vm += (now() - probe.start).min(0.25);
        cost.samples += 1;
        // Coarse browser clocks need many samples. Keep uncertain sites enabled.
        if cost.samples < 512 || (cost.vm + cost.compiled < 4. && cost.samples < 2048) {
            return false;
        }
        cost.done = true;
        if cost.compiled > cost.vm * 1.25 && cost.compiled > 2. {
            self.remove(probe.site);
            return true;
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
        let (heat, id) = self.functions.heat(site);
        if heat.is_empty() {
            heat.resize(
                match site {
                    Site::Call(_) => program.functions.len(),
                    Site::Block(_) => program.code.len(),
                },
                0,
            );
        }
        let hits = &mut heat[id];
        if *hits == DISABLED {
            return false;
        }
        if *hits == HOT {
            return true;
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
            Site::Call(id) => program.functions[id as usize].entry,
            Site::Block(pc) => pc,
        };
        if self.functions.ready.len() >= MAX_KERNELS {
            self.reject(pc, "cache full");
            return false;
        }
        let mut builder = Builder::new(program, metadata);
        let bytes = match site {
            Site::Call(id) => builder.build(id),
            Site::Block(start) => builder.block(start, start.saturating_add(16)).or_else(|| {
                let end = builder.plan.end?;
                builder = Builder::new(program, metadata);
                builder.block(start, end)
            }),
        };
        #[cfg(feature = "vm-profile")]
        {
            let label = match site {
                Site::Call(id) => format!("fn={}", program.functions[id as usize].name),
                Site::Block(pc) => format!("block={pc}"),
            };
            self.decisions.push(format!(
                "{label}\t{}",
                if bytes.is_some() {
                    "eligible"
                } else {
                    builder.reason
                }
            ));
        }
        let Some(bytes) = bytes else { return false };
        if cfg!(feature = "vm-profile") {
            return false;
        }
        let Ok(run) = compile(&bytes) else {
            self.failures += 1;
            return false;
        };
        let (heat, id) = self.functions.heat(site);
        heat[id] = HOT;
        self.functions.ready.insert(
            site,
            Compiled {
                plan: builder.plan,
                run,
                misses: 0,
                cost: Cost::default(),
            },
        );
        true
    }
}
