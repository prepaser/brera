use std::collections::HashSet;

use super::regex_shared::SharedRegex;
use fancy_regex::{
    Assertion, Error, Expr, LookAround, Regex, RegexBuilder, RegexInput, RuntimeError,
};
use smallvec::SmallVec;

const MAX_BYTES: usize = 16 * 1024 * 1024;

type Range = (usize, usize);

#[derive(Clone, Debug)]
pub(super) struct LinearRegex {
    code: Vec<Op>,
    loops: usize,
    starts: usize,
    slots: usize,
    available_bytes: usize,
    thread_bytes: usize,
    key_bytes: usize,
    required_literal: Option<String>,
    required_class: Option<usize>,
    fast_radices: Option<Vec<usize>>,
    fast_count: usize,
    look_count: usize,
}

#[derive(Clone, Debug)]
enum Op {
    Char(char),
    Any {
        newline: bool,
        crlf: bool,
    },
    Class(Regex),
    Assert(Regex),
    Look {
        regex: Regex,
        positive: bool,
        slots: Vec<Option<usize>>,
    },
    LookShared {
        regex: Box<SharedRegex>,
        positive: bool,
    },
    LookRun {
        regex: Regex,
        positive: bool,
        slot: Option<usize>,
        id: usize,
    },
    Anchor,
    Split(usize, usize),
    Jump(usize),
    Start(usize),
    Capture(usize, usize),
    Init(usize),
    Repeat {
        id: usize,
        lo: usize,
        hi: usize,
        greedy: bool,
        end: usize,
    },
    Enter(usize),
    Next {
        id: usize,
        lo: usize,
        hi: usize,
        head: usize,
        end: usize,
    },
    Leave(usize),
    Match,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
struct LoopState {
    count: usize,
    active: bool,
    progress: bool,
}

#[derive(Clone, Debug)]
struct Thread {
    pc: usize,
    start: usize,
    starts: SmallVec<[usize; 8]>,
    captures: SmallVec<[Option<Range>; 8]>,
    loops: SmallVec<[LoopState; 4]>,
}

#[derive(Eq, Hash, PartialEq)]
struct Key {
    pc: usize,
    loops: SmallVec<[LoopState; 4]>,
}

struct Seen {
    entries: HashSet<Key>,
    fast: Vec<u32>,
    radices: Vec<usize>,
    generation: u32,
    key_bytes: usize,
}

impl Seen {
    fn new(count: usize, radices: Option<&[usize]>, key_bytes: usize) -> Self {
        Self {
            entries: HashSet::new(),
            fast: vec![0; count],
            radices: radices.unwrap_or(&[]).to_vec(),
            generation: 0,
            key_bytes,
        }
    }
    fn clear(&mut self) {
        if self.fast.is_empty() {
            self.entries.clear();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.fast.fill(0);
            self.generation = 1;
        }
    }
    fn bytes(&self) -> usize {
        self.entries
            .capacity()
            .saturating_mul(self.key_bytes)
            .saturating_mul(2)
    }
    fn insert(&mut self, pc: usize, loops: &SmallVec<[LoopState; 4]>) -> Result<bool, Error> {
        if self.fast.is_empty() {
            return Ok(self.entries.insert(Key {
                pc,
                loops: loops.clone(),
            }));
        }
        let mut index = pc;
        for (state, radix) in loops.iter().zip(&self.radices) {
            let value = state
                .count
                .saturating_mul(4)
                .saturating_add(usize::from(state.active) * 2)
                .saturating_add(usize::from(state.progress));
            if value >= *radix {
                return Err(limited());
            }
            index = index
                .checked_mul(*radix)
                .and_then(|v| v.checked_add(value))
                .ok_or_else(limited)?;
        }
        let entry = self.fast.get_mut(index).ok_or_else(limited)?;
        if *entry == self.generation {
            return Ok(false);
        }
        *entry = self.generation;
        Ok(true)
    }
}

struct Compiler<'a> {
    code: Vec<Op>,
    physical_slots: &'a [Option<usize>],
    physical: usize,
    loops: usize,
    slots: usize,
    look_count: usize,
}

fn limited() -> Error {
    Error::RuntimeError(RuntimeError::BacktrackLimitExceeded)
}

impl LinearRegex {
    pub(super) fn new(
        pattern: &str,
        physical_slots: &[Option<usize>],
        physical_subtractions: &[Option<usize>],
        slots: usize,
    ) -> Result<Option<Self>, Error> {
        if physical_subtractions.iter().any(Option::is_some) {
            return Ok(None);
        }
        let tree = Expr::parse_tree(pattern)?;
        if !needs_nullable_repeat(&tree.expr) {
            return Ok(None);
        }
        let required_literal = required_literal(&tree.expr).map(str::to_owned);
        let required_class = required_class(&tree.expr).map(str::to_owned);
        let mut compiler = Compiler {
            code: Vec::new(),
            physical_slots,
            physical: 0,
            loops: 0,
            slots,
            look_count: 0,
        };
        if !compiler.emit(&tree.expr)? {
            return Ok(None);
        }
        compiler.code.push(Op::Match);
        let required_class = required_class.and_then(|name| {
            compiler
                .code
                .iter()
                .position(|op| matches!(op, Op::Class(regex) if regex.as_str() == name))
        });
        let starts = compiler.physical + 1;
        let starts_bytes =
            if starts > 8 { starts } else { 0 }.saturating_mul(std::mem::size_of::<usize>());
        let slots_bytes =
            if slots > 8 { slots } else { 0 }.saturating_mul(std::mem::size_of::<Option<Range>>());
        let loops_bytes = if compiler.loops > 4 {
            compiler.loops
        } else {
            0
        }
        .saturating_mul(std::mem::size_of::<LoopState>());
        let thread_bytes = std::mem::size_of::<Thread>()
            .saturating_add(starts_bytes)
            .saturating_add(slots_bytes)
            .saturating_add(loops_bytes);
        let key_bytes = std::mem::size_of::<Key>()
            .saturating_add(loops_bytes)
            .saturating_add(std::mem::size_of::<usize>() * 2);
        let extra_slots = compiler
            .code
            .iter()
            .map(|op| match op {
                Op::LookShared { regex, .. } => regex.program_bytes(),
                Op::Look { slots, .. } => slots
                    .capacity()
                    .saturating_mul(std::mem::size_of::<Option<usize>>()),
                _ => 0,
            })
            .fold(0_usize, usize::saturating_add);
        let code_bytes = compiler
            .code
            .len()
            .saturating_mul(std::mem::size_of::<Op>())
            .saturating_add(extra_slots)
            .saturating_add(required_literal.as_ref().map_or(0, String::capacity))
            .saturating_add(slots.saturating_mul(std::mem::size_of::<Option<Range>>()));
        if code_bytes >= MAX_BYTES {
            return Ok(None);
        }
        let mut radices = vec![0_usize; compiler.loops];
        for op in &compiler.code {
            if let Op::Repeat { id, lo, hi, .. } = op {
                let max = if *hi == usize::MAX { *lo } else { *hi };
                if max <= 3 {
                    radices[*id] = (max + 1) * 4;
                }
            }
        }
        let combinations = radices.iter().try_fold(1_usize, |size, radix| {
            if *radix == 0 {
                None
            } else {
                size.checked_mul(*radix)
            }
        });
        let fast_count = combinations
            .and_then(|size| size.checked_mul(compiler.code.len()))
            .filter(|size| {
                size.saturating_mul(std::mem::size_of::<u32>()) <= (MAX_BYTES - code_bytes) / 4
            })
            .unwrap_or(0);
        let fast_bytes = fast_count * std::mem::size_of::<u32>();
        let look_bytes = compiler
            .look_count
            .saturating_mul(std::mem::size_of::<Option<Range>>());
        if fast_bytes.saturating_add(look_bytes) >= MAX_BYTES - code_bytes {
            return Ok(None);
        }
        let fast_radices = (fast_count != 0).then_some(radices);
        Ok(Some(Self {
            code: compiler.code,
            loops: compiler.loops,
            starts,
            slots,
            available_bytes: MAX_BYTES - code_bytes - fast_bytes - look_bytes,
            thread_bytes,
            key_bytes,
            required_literal,
            required_class,
            fast_radices,
            fast_count,
            look_count: compiler.look_count,
        }))
    }

    pub(super) fn find(
        &self,
        text: &str,
        from: usize,
        g_anchor: usize,
    ) -> Result<Option<Vec<Option<Range>>>, Error> {
        if from > text.len() || !text.is_char_boundary(from) {
            return Ok(None);
        }
        if self
            .required_literal
            .as_ref()
            .is_some_and(|literal| !text[from..].contains(literal))
        {
            return Ok(None);
        }
        if let Some(index) = self.required_class
            && let Op::Class(regex) = &self.code[index]
            && matches!(
                regex.find_input(RegexInput::new(text).from_pos(from)),
                Ok(None)
            )
        {
            return Ok(None);
        }
        let mut seeds = Vec::new();
        let mut current = Vec::new();
        let mut ready = Vec::new();
        let mut stack = Vec::new();
        let mut seen = Seen::new(
            self.fast_count,
            self.fast_radices.as_deref(),
            self.key_bytes,
        );
        let mut best: Option<Vec<Option<Range>>> = None;
        let mut look_cache = vec![None; self.look_count];
        for pos in text[from..]
            .char_indices()
            .map(|(offset, _)| from + offset)
            .chain(std::iter::once(text.len()))
        {
            if best.is_none() {
                seeds.push(Thread {
                    pc: 0,
                    start: pos,
                    starts: std::iter::repeat_n(0, self.starts).collect(),
                    captures: std::iter::repeat_n(None, self.slots).collect(),
                    loops: std::iter::repeat_n(LoopState::default(), self.loops).collect(),
                });
            }
            if seeds
                .len()
                .saturating_mul(self.thread_bytes)
                .saturating_mul(2)
                > self.available_bytes
            {
                return Err(limited());
            }
            ready.clear();
            seen.clear();
            std::mem::swap(&mut seeds, &mut current);
            let pending = current.len();
            let reserved_vectors = seeds
                .capacity()
                .saturating_add(current.capacity())
                .saturating_mul(std::mem::size_of::<Thread>())
                .saturating_mul(2);
            for (index, seed) in current.drain(..).enumerate() {
                self.add(
                    seed,
                    pos,
                    text,
                    g_anchor,
                    pending - index - 1,
                    reserved_vectors,
                    &mut look_cache,
                    &mut ready,
                    &mut stack,
                    &mut seen,
                )?;
            }
            let next = text[pos..].chars().next();
            for mut thread in ready.drain(..) {
                match &self.code[thread.pc] {
                    Op::Match => {
                        thread.captures[0] = Some((thread.start, pos));
                        best = Some(thread.captures.into_vec());
                        break;
                    }
                    op if matches_char(op, text, pos, next, g_anchor)? => {
                        thread.pc += 1;
                        for state in &mut thread.loops {
                            if state.active {
                                state.progress = true;
                            }
                        }
                        seeds.push(thread);
                    }
                    _ => {}
                }
            }
            if seeds.is_empty() && best.is_some() {
                return Ok(best);
            }
        }
        Ok(best)
    }

    #[expect(clippy::too_many_arguments)]
    fn add(
        &self,
        seed: Thread,
        pos: usize,
        text: &str,
        g_anchor: usize,
        pending: usize,
        reserved_vectors: usize,
        look_cache: &mut [Option<Range>],
        ready: &mut Vec<Thread>,
        stack: &mut Vec<Thread>,
        seen: &mut Seen,
    ) -> Result<(), Error> {
        stack.push(seed);
        while let Some(mut thread) = stack.pop() {
            loop {
                let threads = stack
                    .len()
                    .saturating_add(ready.len())
                    .saturating_add(pending)
                    .saturating_add(1);
                let bytes = threads
                    .saturating_mul(self.thread_bytes)
                    .saturating_mul(2)
                    .saturating_add(seen.bytes())
                    .saturating_add(reserved_vectors)
                    .saturating_add(
                        ready
                            .capacity()
                            .saturating_add(stack.capacity())
                            .saturating_mul(std::mem::size_of::<Thread>())
                            .saturating_mul(2),
                    );
                if bytes > self.available_bytes {
                    return Err(limited());
                }
                if !seen.insert(thread.pc, &thread.loops)? {
                    break;
                }
                match &self.code[thread.pc] {
                    Op::Split(first, second) => {
                        let mut alternative = thread.clone();
                        alternative.pc = *second;
                        stack.push(alternative);
                        thread.pc = *first;
                    }
                    Op::Jump(target) => thread.pc = *target,
                    Op::Start(id) => {
                        thread.starts[*id] = pos;
                        thread.pc += 1;
                    }
                    Op::Capture(slot, id) => {
                        thread.captures[*slot] = Some((thread.starts[*id], pos));
                        thread.pc += 1;
                    }
                    Op::Init(id) => {
                        thread.loops[*id] = LoopState::default();
                        thread.pc += 1;
                    }
                    Op::Repeat {
                        id,
                        lo,
                        hi,
                        greedy,
                        end,
                    } => {
                        let count = thread.loops[*id].count;
                        if count >= *hi {
                            thread.pc = *end;
                        } else if count < *lo {
                            thread.pc += 1;
                        } else {
                            let mut alternative = thread.clone();
                            alternative.pc = if *greedy { *end } else { thread.pc + 1 };
                            stack.push(alternative);
                            thread.pc = if *greedy { thread.pc + 1 } else { *end };
                        }
                    }
                    Op::Enter(id) => {
                        thread.loops[*id].active = true;
                        thread.loops[*id].progress = false;
                        thread.pc += 1;
                    }
                    Op::Next {
                        id,
                        lo,
                        hi,
                        head,
                        end,
                    } => {
                        let state = &mut thread.loops[*id];
                        state.count = if *hi == usize::MAX {
                            state.count.saturating_add(1).min(*lo)
                        } else {
                            state.count.saturating_add(1)
                        };
                        thread.pc = if !state.progress && state.count >= *lo {
                            *end
                        } else {
                            *head
                        };
                    }
                    Op::Leave(id) => {
                        thread.loops[*id] = LoopState::default();
                        thread.pc += 1;
                    }
                    Op::Assert(regex) => {
                        if !matches_assertion(regex, text, pos, g_anchor)? {
                            break;
                        }
                        thread.pc += 1;
                    }
                    Op::Look {
                        regex,
                        positive,
                        slots,
                    } => {
                        let input = RegexInput::new(text).from_pos(pos).anchored(true);
                        let input = if pos == g_anchor {
                            input
                        } else {
                            input.continue_from_previous_match_end(false)
                        };
                        let found = regex.captures_input(input)?;
                        if found.is_some() != *positive {
                            break;
                        }
                        if let Some(found) = found {
                            for (index, slot) in slots.iter().enumerate() {
                                if let (Some(slot), Some(value)) = (slot, found.get(index + 1)) {
                                    thread.captures[*slot] = Some((value.start(), value.end()));
                                }
                            }
                        }
                        thread.pc += 1;
                    }
                    Op::LookShared { regex, positive } => {
                        let remaining = self.available_bytes.saturating_sub(bytes);
                        let found = regex.find_anchored(text, pos, g_anchor, remaining)?;
                        if found.is_some() != *positive {
                            break;
                        }
                        if let Some(found) = found {
                            for (slot, value) in found.into_iter().enumerate().skip(1) {
                                if value.is_some() {
                                    thread.captures[slot] = value;
                                }
                            }
                        }
                        thread.pc += 1;
                    }
                    Op::LookRun {
                        regex,
                        positive,
                        slot,
                        id,
                    } => {
                        let cached =
                            look_cache[*id].filter(|(start, end)| *start <= pos && pos < *end);
                        let found = if let Some((_, end)) = cached {
                            Some((pos, end))
                        } else {
                            let input = RegexInput::new(text).from_pos(pos).anchored(true);
                            let input = if pos == g_anchor {
                                input
                            } else {
                                input.continue_from_previous_match_end(false)
                            };
                            let value = regex
                                .find_input(input)?
                                .map(|found| (found.start(), found.end()));
                            look_cache[*id] = value;
                            value
                        };
                        if found.is_some() != *positive {
                            break;
                        }
                        if *positive && let (Some(slot), Some(found)) = (slot, found) {
                            thread.captures[*slot] = Some(found);
                        }
                        thread.pc += 1;
                    }
                    Op::Anchor => {
                        if pos != g_anchor {
                            break;
                        }
                        thread.pc += 1;
                    }
                    Op::Char(_) | Op::Any { .. } | Op::Class(_) | Op::Match => {
                        ready.push(thread);
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

fn required_literal(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Literal { val, casei: false } if !val.is_empty() => Some(val),
        Expr::Concat(nodes) => nodes
            .iter()
            .filter_map(required_literal)
            .max_by_key(|value| value.len()),
        Expr::Group(child) => required_literal(child),
        Expr::Repeat { child, lo, .. } if *lo > 0 => required_literal(child),
        _ => None,
    }
}

fn required_class(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Delegate {
            inner,
            casei: false,
        } => Some(inner),
        Expr::Concat(nodes) => nodes.iter().find_map(required_class),
        Expr::Group(child) => required_class(child),
        Expr::Repeat { child, lo, .. } if *lo > 0 => required_class(child),
        _ => None,
    }
}

pub(super) fn requires_compatible_repeat(pattern: &str) -> Result<bool, Error> {
    let tree = Expr::parse_tree(pattern)?;
    Ok(needs_nullable_repeat(&tree.expr))
}

fn needs_nullable_repeat(expr: &Expr) -> bool {
    match expr {
        Expr::Repeat { child, hi, .. } => {
            (*hi > 1 && nullable(child)) || needs_nullable_repeat(child)
        }
        _ => expr.children_iter().any(needs_nullable_repeat),
    }
}

fn nullable(expr: &Expr) -> bool {
    match expr {
        Expr::Empty
        | Expr::Assertion(_)
        | Expr::LookAround(_, _)
        | Expr::ContinueFromPreviousMatchEnd => true,
        Expr::Literal { val, .. } => val.is_empty(),
        Expr::Any { .. } | Expr::Delegate { .. } | Expr::GeneralNewline { .. } => false,
        Expr::Concat(nodes) => nodes.iter().all(nullable),
        Expr::Alt(nodes) => nodes.iter().any(nullable),
        Expr::Group(child) => nullable(child),
        Expr::AtomicGroup(child) => nullable(child),
        Expr::Repeat { child, lo, .. } => *lo == 0 || nullable(child),
        _ => true,
    }
}

fn matches_assertion(
    regex: &Regex,
    text: &str,
    pos: usize,
    g_anchor: usize,
) -> Result<bool, Error> {
    let input = RegexInput::new(text).from_pos(pos).anchored(true);
    let input = if pos == g_anchor {
        input
    } else {
        input.continue_from_previous_match_end(false)
    };
    Ok(regex.find_input(input)?.is_some())
}

fn matches_char(
    op: &Op,
    text: &str,
    pos: usize,
    value: Option<char>,
    g_anchor: usize,
) -> Result<bool, Error> {
    Ok(match (op, value) {
        (Op::Char(expected), Some(value)) => *expected == value,
        (Op::Any { newline, crlf }, Some(value)) => {
            *newline || (value != '\n' && (!crlf || value != '\r'))
        }
        (Op::Class(regex), Some(_)) => matches_assertion(regex, text, pos, g_anchor)?,
        _ => false,
    })
}

impl Compiler<'_> {
    fn look_pattern(
        &mut self,
        expr: &Expr,
        pattern: &mut String,
        slots: &mut Vec<Option<usize>>,
        tail: bool,
        captured: bool,
        depth: usize,
    ) -> bool {
        if depth > 16 {
            return false;
        }
        match expr {
            Expr::Empty => true,
            Expr::Assertion(assertion) if supported_assertion(assertion) => {
                assertion_pattern(expr, pattern);
                true
            }
            Expr::ContinueFromPreviousMatchEnd => {
                pattern.push_str(r"\G");
                true
            }
            Expr::Literal { val, casei: false } if val.chars().count() <= 2 => {
                expr.to_str(pattern, 0);
                true
            }
            Expr::Any { .. } | Expr::Delegate { casei: false, .. } => {
                expr.to_str(pattern, 0);
                true
            }
            Expr::Group(child) => {
                self.physical += 1;
                let Some(slot) = self.physical_slots.get(self.physical).copied() else {
                    return false;
                };
                if slot.is_some_and(|slot| slot == 0 || slot >= self.slots) {
                    return false;
                }
                slots.push(slot);
                pattern.push('(');
                if !self.look_pattern(child, pattern, slots, tail, true, depth + 1) {
                    return false;
                }
                pattern.push(')');
                true
            }
            Expr::Concat(nodes) if nodes.len() <= 8 => {
                for (index, node) in nodes.iter().enumerate() {
                    if !self.look_pattern(
                        node,
                        pattern,
                        slots,
                        tail && index + 1 == nodes.len(),
                        captured,
                        depth + 1,
                    ) {
                        return false;
                    }
                }
                true
            }
            Expr::Alt(nodes) if nodes.len() <= 8 => {
                pattern.push_str("(?:");
                for (index, node) in nodes.iter().enumerate() {
                    if index != 0 {
                        pattern.push('|');
                    }
                    if !self.look_pattern(node, pattern, slots, tail, captured, depth + 1) {
                        return false;
                    }
                }
                pattern.push(')');
                true
            }
            Expr::Repeat {
                child,
                lo,
                hi,
                greedy,
            } => {
                let has_group = matches!(child.as_ref(), Expr::Group(_))
                    || child.has_descendant(|expr| matches!(expr, Expr::Group(_)));
                if tail && !captured && !has_group && *lo <= 1 {
                    if *lo == 0 {
                        return true;
                    }
                    return self.look_pattern(child, pattern, slots, false, false, depth + 1);
                }
                if *hi == usize::MAX && !simple_consuming_atom(child) {
                    return false;
                }
                pattern.push_str("(?:");
                if !self.look_pattern(child, pattern, slots, false, captured, depth + 1) {
                    return false;
                }
                if *hi == usize::MAX {
                    pattern.push_str(&format!("){{{lo},}}"));
                } else {
                    pattern.push_str(&format!("){{{lo},{hi}}}"));
                }
                if !greedy {
                    pattern.push('?');
                }
                true
            }
            _ => false,
        }
    }

    fn emit(&mut self, expr: &Expr) -> Result<bool, Error> {
        Ok(match expr {
            Expr::Empty => true,
            Expr::Literal { val, casei: false } => {
                self.code.extend(val.chars().map(Op::Char));
                true
            }
            Expr::Any { newline, crlf } => {
                self.code.push(Op::Any {
                    newline: *newline,
                    crlf: *crlf,
                });
                true
            }
            Expr::Delegate {
                inner,
                casei: false,
            } => {
                self.code.push(Op::Class(build(inner)?));
                true
            }
            Expr::Assertion(assertion) => {
                if !supported_assertion(assertion) {
                    return Ok(false);
                }
                let mut pattern = String::new();
                assertion_pattern(expr, &mut pattern);
                self.code.push(Op::Assert(build(&pattern)?));
                true
            }
            Expr::ContinueFromPreviousMatchEnd => {
                self.code.push(Op::Anchor);
                true
            }
            Expr::LookAround(inner, kind @ (LookAround::LookAhead | LookAround::LookAheadNeg)) => {
                if let Expr::Group(captured) = inner.as_ref()
                    && let Expr::Repeat {
                        child,
                        lo: 1,
                        hi: usize::MAX,
                        greedy: true,
                    } = captured.as_ref()
                    && simple_consuming_atom(child)
                {
                    self.physical += 1;
                    let Some(slot) = self.physical_slots.get(self.physical).copied() else {
                        return Ok(false);
                    };
                    if slot.is_some_and(|slot| slot == 0 || slot >= self.slots) {
                        return Ok(false);
                    }
                    let mut pattern = String::from("(?:");
                    child.to_str(&mut pattern, 0);
                    pattern.push_str(")+");
                    let id = self.look_count;
                    self.look_count += 1;
                    self.code.push(Op::LookRun {
                        regex: build(&pattern)?,
                        positive: matches!(kind, LookAround::LookAhead),
                        slot,
                        id,
                    });
                    return Ok(true);
                }
                let mut pattern = String::new();
                let mut slots = Vec::new();
                if !self.look_pattern(inner, &mut pattern, &mut slots, true, false, 0) {
                    return Ok(false);
                }
                if needs_nullable_repeat(inner) {
                    let mut physical = vec![Some(0)];
                    physical.extend(slots);
                    let subtractions = vec![None; physical.len()];
                    let regex = SharedRegex::new(&pattern, &physical, &subtractions, self.slots)?;
                    self.code.push(Op::LookShared {
                        regex: Box::new(regex),
                        positive: matches!(kind, LookAround::LookAhead),
                    });
                } else {
                    self.code.push(Op::Look {
                        regex: build(&pattern)?,
                        positive: matches!(kind, LookAround::LookAhead),
                        slots,
                    });
                }
                true
            }
            Expr::Concat(nodes) => {
                for node in nodes {
                    if !self.emit(node)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Alt(nodes) => {
                let mut jumps = Vec::new();
                for (index, node) in nodes.iter().enumerate() {
                    let split = self.code.len();
                    if index + 1 < nodes.len() {
                        self.code.push(Op::Jump(0));
                    }
                    if !self.emit(node)? {
                        return Ok(false);
                    }
                    if index + 1 < nodes.len() {
                        jumps.push(self.code.len());
                        self.code.push(Op::Jump(0));
                        self.code[split] = Op::Split(split + 1, self.code.len());
                    }
                }
                let end = self.code.len();
                for jump in jumps {
                    self.code[jump] = Op::Jump(end);
                }
                true
            }
            Expr::Group(node) => {
                self.physical += 1;
                let id = self.physical;
                let Some(slot) = self.physical_slots.get(id).copied() else {
                    return Ok(false);
                };
                if slot.is_some_and(|slot| slot == 0 || slot >= self.slots) {
                    return Ok(false);
                }
                if slot.is_some() {
                    self.code.push(Op::Start(id));
                }
                if !self.emit(node)? {
                    return Ok(false);
                }
                if let Some(slot) = slot {
                    self.code.push(Op::Capture(slot, id));
                }
                true
            }
            Expr::Repeat {
                child,
                lo,
                hi,
                greedy,
            } => {
                if *hi == 1 {
                    if *lo == 1 {
                        return self.emit(child);
                    }
                    let split = self.code.len();
                    self.code.push(Op::Jump(0));
                    if !self.emit(child)? {
                        return Ok(false);
                    }
                    let end = self.code.len();
                    self.code[split] = if *greedy {
                        Op::Split(split + 1, end)
                    } else {
                        Op::Split(end, split + 1)
                    };
                    return Ok(true);
                }
                let id = self.loops;
                self.loops += 1;
                self.code.push(Op::Init(id));
                let head = self.code.len();
                self.code.push(Op::Jump(0));
                self.code.push(Op::Enter(id));
                if !self.emit(child)? {
                    return Ok(false);
                }
                let next = self.code.len();
                self.code.push(Op::Jump(0));
                let end = self.code.len();
                self.code.push(Op::Leave(id));
                self.code[head] = Op::Repeat {
                    id,
                    lo: *lo,
                    hi: *hi,
                    greedy: *greedy,
                    end,
                };
                self.code[next] = Op::Next {
                    id,
                    lo: *lo,
                    hi: *hi,
                    head,
                    end,
                };
                true
            }
            _ => false,
        })
    }
}

fn build(pattern: &str) -> Result<Regex, Error> {
    RegexBuilder::new(pattern)
        .allow_input_assertion_overrides(true)
        .build()
}

fn simple_consuming_atom(expr: &Expr) -> bool {
    match expr {
        Expr::Literal { val, casei: false } => val.chars().count() == 1,
        Expr::Any { .. } | Expr::Delegate { casei: false, .. } => true,
        _ => false,
    }
}

fn assertion_pattern(expr: &Expr, output: &mut String) {
    match expr {
        Expr::Assertion(Assertion::StartText) => output.push_str(r"\A"),
        Expr::Assertion(Assertion::EndText) => output.push_str(r"\z"),
        Expr::Assertion(Assertion::EndTextIgnoreTrailingNewlines { crlf: false }) => {
            output.push_str(r"(?=\z|\n\z)");
        }
        Expr::Assertion(Assertion::WordBoundary) => output.push_str(r"\b"),
        Expr::Assertion(Assertion::NotWordBoundary) => output.push_str(r"\B"),
        Expr::Concat(nodes) => {
            for node in nodes {
                assertion_pattern(node, output);
            }
        }
        Expr::Alt(nodes) => {
            output.push_str("(?:");
            for (index, node) in nodes.iter().enumerate() {
                if index != 0 {
                    output.push('|');
                }
                assertion_pattern(node, output);
            }
            output.push(')');
        }
        _ => expr.to_str(output, 0),
    }
}

fn supported_assertion(assertion: &Assertion) -> bool {
    matches!(
        assertion,
        Assertion::StartText
            | Assertion::EndText
            | Assertion::EndTextIgnoreTrailingNewlines { crlf: false }
            | Assertion::StartLine { crlf: false }
            | Assertion::EndLine { crlf: false }
            | Assertion::WordBoundary
            | Assertion::NotWordBoundary
    )
}
