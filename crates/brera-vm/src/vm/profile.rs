use super::{CallFrame, VariableId, Vm};
use std::{collections::HashMap, fmt::Write};

#[derive(Default, Clone)]
struct Cost {
    calls: u64,
    own: f64,
    total: f64,
}

#[derive(Default)]
struct SearchCost {
    requests: u64,
    hits: u64,
    cells: u64,
    invalidations: u64,
    entries: u64,
}

#[derive(Default)]
pub(super) struct Profile {
    clock: Option<fn() -> f64>,
    start: f64,
    stack: Vec<Option<u32>>,
    costs: Vec<Cost>,
    searches: HashMap<(VariableId, Option<u32>), SearchCost>,
    capacity_evictions: u64,
    capacity_entries: u64,
    capacity_bytes: u64,
    global_clears: u64,
    global_entries: u64,
    global_bytes: u64,
    oversized_keys: u64,
    peak_entries: usize,
    peak_bytes: usize,
}

impl Profile {
    pub(super) fn search(&mut self, variable: VariableId, function: Option<u32>, hit: bool) {
        if self.clock.is_some() {
            let cost = self.searches.entry((variable, function)).or_default();
            cost.requests += 1;
            cost.hits += u64::from(hit);
        }
    }

    pub(super) fn search_cells(&mut self, variable: VariableId, function: Option<u32>, cells: u64) {
        if self.clock.is_some() {
            self.searches.entry((variable, function)).or_default().cells += cells;
        }
    }

    pub(super) fn search_invalidation(
        &mut self,
        variable: VariableId,
        function: Option<u32>,
        entries: usize,
    ) {
        if self.clock.is_some() {
            let cost = self.searches.entry((variable, function)).or_default();
            cost.invalidations += 1;
            cost.entries += entries as u64;
        }
    }

    pub(super) fn search_capacity(&mut self, entries: usize, bytes: usize) {
        if self.clock.is_some() {
            self.capacity_evictions += 1;
            self.capacity_entries += entries as u64;
            self.capacity_bytes += bytes as u64;
        }
    }

    pub(super) fn search_oversized_key(&mut self) {
        if self.clock.is_some() {
            self.oversized_keys += 1;
        }
    }

    pub(super) fn search_global_clear(&mut self, entries: usize, bytes: usize) {
        if self.clock.is_some() && entries != 0 {
            self.global_clears += 1;
            self.global_entries += entries as u64;
            self.global_bytes += bytes as u64;
        }
    }

    pub(super) fn search_occupancy(&mut self, entries: usize, bytes: usize) {
        if self.clock.is_some() {
            self.peak_entries = self.peak_entries.max(entries);
            self.peak_bytes = self.peak_bytes.max(bytes);
        }
    }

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
        p.search_occupancy(self.array_find_cache_entries, self.array_find_cache_bytes);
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

    pub fn take_search_profile(&mut self) -> String {
        let mut out = String::from(
            "BRERA_SEARCH_PROFILE\tkind\tvariable\tcaller\trequests\thits\tcells\tinvalidations\tentries\n",
        );
        let mut searches: Vec<_> = self.profile.searches.drain().collect();
        searches.sort_unstable_by_key(|(key, _)| *key);
        for ((variable, function), cost) in searches {
            let name = self
                .program
                .variables
                .get(variable as usize)
                .map_or("", String::as_str);
            let caller = function
                .and_then(|id| self.program.function(id))
                .map_or("", |function| function.name.as_str());
            let _ = writeln!(
                out,
                "search\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                name.replace(['\t', '\n', '\r'], " "),
                caller.replace(['\t', '\n', '\r'], " "),
                cost.requests,
                cost.hits,
                cost.cells,
                cost.invalidations,
                cost.entries,
            );
        }
        let profile = &mut self.profile;
        out.push_str("BRERA_SEARCH_CAPACITY\tevictions\tentries_removed\tbytes_removed\toversized_keys\tpeak_entries\tpeak_bytes\tglobal_clears\tglobal_entries\tglobal_bytes\n");
        let _ = writeln!(
            out,
            "capacity\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            std::mem::take(&mut profile.capacity_evictions),
            std::mem::take(&mut profile.capacity_entries),
            std::mem::take(&mut profile.capacity_bytes),
            std::mem::take(&mut profile.oversized_keys),
            std::mem::take(&mut profile.peak_entries),
            std::mem::take(&mut profile.peak_bytes),
            std::mem::take(&mut profile.global_clears),
            std::mem::take(&mut profile.global_entries),
            std::mem::take(&mut profile.global_bytes),
        );
        out
    }
}
