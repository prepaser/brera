use fancy_regex::{Error, Expr, LookAround, Regex, RegexBuilder, RuntimeError};
use smallvec::SmallVec;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;

type Range = (usize, usize);

#[derive(Clone, Debug)]
pub(super) struct SharedRegex {
    program: Program,
    slots: usize,
    starts: usize,
    counters: usize,
}

#[derive(Clone, Debug)]
struct Program {
    code: Vec<Op>,
    reverse: bool,
}

#[derive(Clone, Debug)]
enum Op {
    Atom(Regex, usize),
    Start(usize),
    Capture(Option<usize>, Option<usize>, usize),
    Backref(usize, bool),
    Exists(usize),
    Split(usize, usize),
    Jump(usize),
    Init(usize),
    Repeat {
        counter: usize,
        lo: usize,
        hi: usize,
        greedy: bool,
        end: usize,
    },
    Next {
        counter: usize,
        head: usize,
        end: usize,
    },
    Look(Program, bool),
    Atomic(Program),
    If(Program, usize, usize),
}

#[derive(Clone)]
struct State {
    pc: usize,
    pos: usize,
    starts: Vec<usize>,
    counters: Vec<(usize, usize)>,
}

struct Backtrack {
    state: State,
    capture_mark: usize,
}

enum CaptureChange {
    Push(usize),
    Pop(usize, Range),
}

struct CaptureState {
    groups: Vec<Vec<Range>>,
    trail: Vec<CaptureChange>,
    allocated_bytes: usize,
}

struct CachedBackref {
    range: Range,
    regex: Regex,
    bytes: usize,
}

#[derive(Default)]
struct BackrefCache {
    entries: SmallVec<[CachedBackref; 8]>,
    bytes: usize,
}

struct Budget {
    steps: usize,
    bytes: usize,
    backref_work: usize,
    limit: usize,
}

const MAX_STEPS: usize = 1_000_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_BACKREF_CACHE_BYTES: usize = MAX_BYTES;

fn exhausted() -> Error {
    Error::RuntimeError(RuntimeError::BacktrackLimitExceeded)
}

fn grown_capacity(current: usize, length: usize) -> Result<usize, Error> {
    let minimum = length.checked_add(1).ok_or_else(exhausted)?;
    Ok(current.saturating_mul(2).max(minimum).max(1))
}

impl SharedRegex {
    pub fn new(
        pattern: &str,
        physical_slots: &[Option<usize>],
        physical_subtractions: &[Option<usize>],
        slots: usize,
    ) -> Result<Self, Error> {
        let tree = Expr::parse_tree(pattern)?;
        let mut compiler = Compiler {
            physical_slots,
            physical_subtractions,
            physical: 0,
            counters: 0,
        };
        let node = compiler.node(&tree.expr)?;
        Ok(Self {
            program: node.program(false),
            slots,
            starts: compiler.physical + 1,
            counters: compiler.counters,
        })
    }

    pub fn find(
        &self,
        text: &str,
        from: usize,
        g_anchor: usize,
    ) -> Result<Option<Vec<Option<Range>>>, Error> {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: 0,
            backref_work: 0,
            limit: MAX_BYTES,
        };
        let mut backrefs = BackrefCache::default();
        for start in text[from..]
            .char_indices()
            .map(|(offset, _)| from + offset)
            .chain(std::iter::once(text.len()))
        {
            let mut captures = CaptureState::new(self.slots, &mut budget)?;
            let state = State {
                pc: 0,
                pos: start,
                starts: vec![0; self.starts],
                counters: vec![(0, 0); self.counters],
            };
            let result = (|| {
                let Some(state) = self.program.run(
                    text,
                    state,
                    &mut captures,
                    &mut backrefs,
                    &mut budget,
                    (0, g_anchor),
                )?
                else {
                    return Ok(None);
                };
                captures.result(start, state.pos, &mut budget).map(Some)
            })();
            budget.release(captures.allocated_bytes);
            if let Some(result) = result? {
                budget.release(backrefs.bytes);
                return Ok(Some(result));
            }
        }
        budget.release(backrefs.bytes);
        Ok(None)
    }

    pub(super) fn find_anchored(
        &self,
        text: &str,
        start: usize,
        g_anchor: usize,
        limit: usize,
    ) -> Result<Option<Vec<Option<Range>>>, Error> {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: 0,
            backref_work: 0,
            limit: limit.min(MAX_BYTES),
        };
        let mut backrefs = BackrefCache::default();
        let mut captures = CaptureState::new(self.slots, &mut budget)?;
        let state = State {
            pc: 0,
            pos: start,
            starts: vec![0; self.starts],
            counters: vec![(0, 0); self.counters],
        };
        let result = self.program.run(
            text,
            state,
            &mut captures,
            &mut backrefs,
            &mut budget,
            (0, g_anchor),
        )?;
        match result {
            Some(state) => captures.result(start, state.pos, &mut budget).map(Some),
            None => Ok(None),
        }
    }

    pub(super) fn program_bytes(&self) -> usize {
        let mut pending = vec![&self.program];
        let mut bytes = 0_usize;
        while let Some(program) = pending.pop() {
            bytes = bytes.saturating_add(
                program
                    .code
                    .capacity()
                    .saturating_mul(std::mem::size_of::<Op>()),
            );
            for op in &program.code {
                match op {
                    Op::Look(child, _) | Op::Atomic(child) => pending.push(child),
                    Op::If(child, _, _) => pending.push(child),
                    _ => {}
                }
            }
        }
        bytes
    }
}

impl Budget {
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.bytes = self
            .bytes
            .checked_add(bytes)
            .filter(|bytes| *bytes <= self.limit)
            .ok_or_else(exhausted)?;
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        self.bytes = self.bytes.saturating_sub(bytes);
    }

    fn charge_backref_work(&mut self, bytes: usize) -> Result<(), Error> {
        self.backref_work = self
            .backref_work
            .checked_add(bytes)
            .filter(|work| *work <= MAX_BYTES)
            .ok_or_else(exhausted)?;
        Ok(())
    }
}

impl BackrefCache {
    fn get_or_compile(
        &mut self,
        range: Range,
        value: &str,
        budget: &mut Budget,
    ) -> Result<(Regex, usize), Error> {
        if let Some(entry) = self.entries.iter().find(|entry| entry.range == range) {
            return Ok((entry.regex.clone(), 0));
        }

        budget.charge_backref_work(value.len())?;
        let pattern = dotnet_case_pattern(value);
        let pattern_len = pattern.len();
        let mut nodes = 0_usize;
        for _ in value.chars() {
            nodes = nodes.checked_add(1).ok_or_else(exhausted)?;
        }
        let ast_node_bytes = size_of::<Expr>()
            .checked_mul(4)
            .and_then(|bytes| bytes.checked_add(32))
            .ok_or_else(exhausted)?;
        let ast_bytes = nodes.checked_mul(ast_node_bytes).ok_or_else(exhausted)?;
        let delegate_limit = pattern_len
            .checked_mul(32)
            .and_then(|bytes| bytes.checked_add(4096))
            .ok_or_else(exhausted)?;
        let bytes = pattern_len
            .checked_mul(6)
            .and_then(|bytes| bytes.checked_add(ast_bytes))
            .and_then(|bytes| bytes.checked_add(delegate_limit))
            .and_then(|bytes| bytes.checked_add(size_of::<Regex>() + size_of::<CachedBackref>()))
            .ok_or_else(exhausted)?;

        let cache = bytes <= MAX_BACKREF_CACHE_BYTES;
        if cache {
            while self.entries.len() == self.entries.capacity()
                || self.bytes > MAX_BACKREF_CACHE_BYTES.saturating_sub(bytes)
                || budget.bytes > MAX_BYTES.saturating_sub(bytes)
            {
                let Some(entry) = self.entries.first() else {
                    break;
                };
                let released = entry.bytes;
                self.entries.remove(0);
                self.bytes = self.bytes.saturating_sub(released);
                budget.release(released);
            }
        }
        budget.charge(bytes)?;
        if let Err(error) = budget.charge_backref_work(pattern_len) {
            budget.release(bytes);
            return Err(error);
        }

        let regex = match RegexBuilder::new(&pattern)
            .delegate_size_limit(delegate_limit)
            .build()
        {
            Ok(regex) => regex,
            Err(_) => {
                budget.release(bytes);
                return Err(exhausted());
            }
        };

        if cache {
            self.entries.push(CachedBackref {
                range,
                regex: regex.clone(),
                bytes,
            });
            self.bytes += bytes;
            Ok((regex, 0))
        } else {
            Ok((regex, bytes))
        }
    }
}

fn dotnet_case_pattern(value: &str) -> String {
    let mut pattern = String::from(r"\A");
    pattern.push_str(&dotnet_case_fragment(value));
    pattern
}

fn dotnet_case_fragment(value: &str) -> String {
    value.chars().map(dotnet_case_character).collect::<String>()
}

const CASE_PATTERN_LIMIT: usize = 1024 * 1024;

fn dotnet_case_character(character: char) -> String {
    let key = dotnet_lower_key(character);
    let mut output = String::from("[");
    let mut start = None;
    let mut previous = 0_u32;
    if let Ok(index) = dotnet_case_groups().binary_search_by_key(&key, |(key, _)| *key) {
        let units = &dotnet_case_groups()[index].1;
        for &unit in units {
            let value = encoded_unit(unit);
            if start.is_none() {
                start = Some(value);
            } else if value != previous + 1 {
                append_case_range(&mut output, start.take().unwrap(), previous);
                start = Some(value);
            }
            previous = value;
        }
    }
    if let Some(start) = start {
        append_case_range(&mut output, start, previous);
    } else {
        let value = if character as u32 <= u32::from(u16::MAX) {
            encoded_unit(character as u16)
        } else {
            character as u32
        };
        append_case_range(&mut output, value, value);
    }
    output.push(']');
    output
}

fn append_case_range(output: &mut String, start: u32, end: u32) {
    output.push_str(&format!(r"\x{{{start:x}}}"));
    if start != end {
        output.push('-');
        output.push_str(&format!(r"\x{{{end:x}}}"));
    }
}

fn dotnet_lower_key(character: char) -> u32 {
    character
        .to_lowercase()
        .next()
        .filter(|_| character.to_lowercase().count() == 1)
        .map_or(character as u32, |value| value as u32)
}

fn dotnet_lower_key_for_unit(unit: u16) -> u32 {
    dotnet_lower_keys()[usize::from(unit)]
}

fn dotnet_lower_keys() -> &'static [u32; 0x10000] {
    static KEYS: OnceLock<Box<[u32; 0x10000]>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys = Box::new([0; 0x10000]);
        for unit in 0..=u16::MAX {
            keys[usize::from(unit)] = if (0xd800..=0xdfff).contains(&unit) {
                encoded_unit(unit)
            } else {
                dotnet_lower_key(
                    char::from_u32(u32::from(unit)).expect("non-surrogate UTF-16 unit"),
                )
            };
        }
        keys
    })
}

fn dotnet_case_groups() -> &'static Vec<(u32, Box<[u16]>)> {
    static GROUPS: OnceLock<Vec<(u32, Box<[u16]>)>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        let mut entries = Vec::with_capacity(0x10000);
        for unit in 0..=u16::MAX {
            entries.push((dotnet_lower_key_for_unit(unit), unit));
        }
        entries.sort_unstable_by_key(|(key, _)| *key);
        let mut groups = Vec::new();
        let mut index = 0;
        while index < entries.len() {
            let key = entries[index].0;
            let end = entries[index..]
                .iter()
                .position(|(candidate, _)| *candidate != key)
                .map_or(entries.len(), |offset| index + offset);
            if end - index > 1 {
                groups.push((
                    key,
                    entries[index..end]
                        .iter()
                        .map(|(_, unit)| *unit)
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                ));
            }
            index = end;
        }
        groups
    })
}

fn encoded_unit(unit: u16) -> u32 {
    if (0xd800..=0xdfff).contains(&unit) {
        0xf0000 + u32::from(unit - 0xd800)
    } else {
        u32::from(unit)
    }
}

fn dotnet_case_delegate(inner: &str) -> Result<String, Error> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(pattern) = cache
        .lock()
        .expect("case class cache is not poisoned")
        .get(inner)
    {
        return Ok(pattern.clone());
    }
    let matches = dotnet_case_class(inner)?;
    let mut output = String::from("[");
    let mut start = None;
    let mut previous = 0_u32;
    for unit in 0..=u16::MAX {
        if matches[usize::from(unit)] {
            let value = encoded_unit(unit);
            if start.is_none() {
                start = Some(value);
            } else if value != previous + 1 {
                append_case_range(&mut output, start.take().unwrap(), previous);
                start = Some(value);
            }
            previous = value;
        }
    }
    if let Some(start) = start {
        append_case_range(&mut output, start, previous);
    }
    output.push(']');
    if output == "[]" {
        output = "[a&&[^a]]".into();
    }
    if output.len() > CASE_PATTERN_LIMIT {
        return Err(Error::CompileError(Box::new(
            fancy_regex::CompileError::FeatureNotYetSupported(
                "case-insensitive character class exceeds its size limit".into(),
            ),
        )));
    }
    let mut entries = cache.lock().expect("case class cache is not poisoned");
    if entries.len() < 64 {
        entries.insert(inner.to_owned(), output.clone());
    }
    Ok(output)
}

fn dotnet_case_class(inner: &str) -> Result<Box<[bool]>, Error> {
    dotnet_case_class_at(inner, 0)
}

fn dotnet_case_class_at(inner: &str, depth: usize) -> Result<Box<[bool]>, Error> {
    if depth > 128 {
        return Err(Error::CompileError(Box::new(
            fancy_regex::CompileError::FeatureNotYetSupported(
                "case-insensitive character class nesting exceeds its limit".into(),
            ),
        )));
    }
    if let Some(body) = inner
        .strip_prefix("[^")
        .and_then(|body| body.strip_suffix(']'))
    {
        let mut values = dotnet_case_class_at(&format!("[{body}]"), depth + 1)?;
        for value in &mut values {
            *value = !*value;
        }
        return Ok(values);
    }
    if let Some(nested) = single_nested_class(inner) {
        return dotnet_case_class_at(nested, depth + 1);
    }
    if let Some(marker) = class_intersection(inner) {
        let mut base = dotnet_case_class_at(&inner[1..marker], depth + 1)?;
        let intersection = dotnet_case_class_at(&inner[marker + 2..inner.len() - 1], depth + 1)?;
        for unit in 0..0x10000 {
            base[unit] &= intersection[unit];
        }
        return Ok(base);
    }

    if let Some(union) = case_class_union(inner, depth)? {
        return Ok(union);
    }

    let matcher = Regex::new(&dotnet_case_categories(inner))?;
    let mut raw = vec![false; 0x10000].into_boxed_slice();
    for unit in 0..=u16::MAX {
        let source = char::from_u32(encoded_unit(unit))
            .expect("encoded UTF-16 unit is a valid Unicode scalar")
            .to_string();
        raw[usize::from(unit)] = matcher
            .find(&source)?
            .is_some_and(|found| found.start() == 0 && found.end() == source.len());
    }

    let negative = inner.as_bytes().get(1) == Some(&b'^');
    let mut groups = vec![negative; 0x10000].into_boxed_slice();
    for unit in 0..=u16::MAX {
        let key = dotnet_lower_key_for_unit(unit);
        let index = canonical_unit(key).map_or(usize::from(unit), usize::from);
        if negative {
            groups[index] &= raw[usize::from(unit)];
        } else {
            groups[index] |= raw[usize::from(unit)];
        }
    }
    let mut output = vec![false; 0x10000].into_boxed_slice();
    for unit in 0..=u16::MAX {
        let key = dotnet_lower_key_for_unit(unit);
        output[usize::from(unit)] =
            canonical_unit(key).is_some_and(|canonical| groups[usize::from(canonical)]);
    }
    Ok(output)
}

fn dotnet_case_categories(inner: &str) -> String {
    let mut output = String::with_capacity(inner.len());
    let mut chars = inner.char_indices();
    while let Some((index, value)) = chars.next() {
        output.push(value);
        if value != '\\' {
            continue;
        }
        let rest = &inner[index..];
        if let Some((_, negative)) = [
            (r"\p{Lu}", false),
            (r"\p{Ll}", false),
            (r"\p{Lt}", false),
            (r"\P{Lu}", true),
            (r"\P{Ll}", true),
            (r"\P{Lt}", true),
        ]
        .into_iter()
        .find(|(prefix, _)| {
            rest.starts_with(&prefix[..2])
                && rest
                    .get(2..prefix.len())
                    .is_some_and(|category| category.eq_ignore_ascii_case(&prefix[2..]))
        }) {
            output.pop();
            output.push_str(if negative {
                r"[^[\p{Lu}\p{Ll}\p{Lt}]]"
            } else {
                r"[\p{Lu}\p{Ll}\p{Lt}]"
            });
            for _ in 0..5 {
                chars.next();
            }
        } else if let Some((_, escaped)) = chars.next() {
            output.push(escaped);
        }
    }
    output
}

fn case_class_union(inner: &str, depth: usize) -> Result<Option<Box<[bool]>>, Error> {
    if !inner.starts_with('[') || !inner.ends_with(']') || inner.as_bytes().get(1) == Some(&b'^') {
        return Ok(None);
    }
    let bytes = inner.as_bytes();
    let mut parts = Vec::new();
    let mut direct_start = 1;
    let mut index = 1;
    let mut escaped = false;
    while index < bytes.len() - 1 {
        let byte = bytes[index];
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            index += 1;
            continue;
        }
        if byte != b'[' {
            index += 1;
            continue;
        }
        let nested_start = index;
        let mut nested_depth = 1;
        index += 1;
        let mut nested_escaped = false;
        while index < bytes.len() - 1 && nested_depth != 0 {
            let nested_byte = bytes[index];
            if nested_escaped {
                nested_escaped = false;
            } else if nested_byte == b'\\' {
                nested_escaped = true;
            } else if nested_byte == b'[' {
                nested_depth += 1;
            } else if nested_byte == b']' {
                nested_depth -= 1;
            }
            index += 1;
        }
        if nested_depth != 0 {
            return Ok(None);
        }
        if nested_start > direct_start {
            parts.push((false, &inner[direct_start..nested_start]));
        }
        parts.push((true, &inner[nested_start..index]));
        direct_start = index;
    }
    if parts.is_empty() {
        return Ok(None);
    }
    if direct_start < bytes.len() - 1 {
        parts.push((false, &inner[direct_start..bytes.len() - 1]));
    }

    let mut output = vec![false; 0x10000].into_boxed_slice();
    for (nested, part) in parts {
        let class = if nested {
            dotnet_case_class_at(part, depth + 1)?
        } else {
            dotnet_case_class_at(&format!("[{part}]"), depth + 1)?
        };
        for unit in 0..0x10000 {
            output[unit] |= class[unit];
        }
    }
    Ok(Some(output))
}

fn single_nested_class(inner: &str) -> Option<&str> {
    if !inner.starts_with("[[") || !inner.ends_with("]]") {
        return None;
    }
    let bytes = inner.as_bytes();
    let mut depth = 0;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate().skip(1).take(bytes.len() - 2) {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 && index != bytes.len() - 2 {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(&inner[1..inner.len() - 1])
}

fn canonical_unit(key: u32) -> Option<u16> {
    if (0xf0000..=0xf07ff).contains(&key) {
        Some((key - 0xf0000) as u16 + 0xd800)
    } else if key <= u32::from(u16::MAX) {
        Some(key as u16)
    } else {
        None
    }
}

fn class_intersection(inner: &str) -> Option<usize> {
    let bytes = inner.as_bytes();
    let mut depth = 0;
    let mut escaped = false;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            index += 1;
            continue;
        }
        match byte {
            b'[' => {
                depth += 1;
                index += 1;
            }
            b']' => {
                depth -= 1;
                index += 1;
            }
            b'&' if depth == 1
                && bytes.get(index + 1) == Some(&b'&')
                && bytes.get(index + 2) == Some(&b'[') =>
            {
                return Some(index);
            }
            _ => index += 1,
        }
    }
    None
}

impl CaptureState {
    fn new(slots: usize, budget: &mut Budget) -> Result<Self, Error> {
        let requested = slots
            .checked_mul(size_of::<Vec<Range>>())
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .ok_or_else(exhausted)?;
        budget.charge(requested)?;
        let mut groups = Vec::new();
        if groups.try_reserve_exact(slots).is_err() {
            budget.release(requested);
            return Err(exhausted());
        }
        let allocated_bytes = size_of::<Self>() + groups.capacity() * size_of::<Vec<Range>>();
        if allocated_bytes > requested {
            if budget.charge(allocated_bytes - requested).is_err() {
                budget.release(requested);
                return Err(exhausted());
            }
        } else {
            budget.release(requested - allocated_bytes);
        }
        groups.resize_with(slots, Vec::new);
        Ok(Self {
            groups,
            trail: Vec::new(),
            allocated_bytes,
        })
    }

    fn mark(&self) -> usize {
        self.trail.len()
    }

    fn last(&self, slot: usize) -> Option<Range> {
        self.groups[slot].last().copied()
    }

    fn push(&mut self, slot: usize, range: Range, budget: &mut Budget) -> Result<(), Error> {
        self.reserve_group(slot, budget)?;
        self.reserve_trail(budget)?;
        self.groups[slot].push(range);
        self.trail.push(CaptureChange::Push(slot));
        Ok(())
    }

    fn pop(&mut self, slot: usize, budget: &mut Budget) -> Result<bool, Error> {
        if self.groups[slot].is_empty() {
            return Ok(false);
        }
        self.reserve_trail(budget)?;
        let range = self.groups[slot]
            .pop()
            .expect("checked nonempty capture stack");
        self.trail.push(CaptureChange::Pop(slot, range));
        Ok(true)
    }

    fn rollback(&mut self, mark: usize) {
        while self.trail.len() > mark {
            match self.trail.pop().expect("capture trail mark is valid") {
                CaptureChange::Push(slot) => {
                    self.groups[slot].pop();
                }
                CaptureChange::Pop(slot, range) => self.groups[slot].push(range),
            }
        }
    }

    fn result(
        &self,
        start: usize,
        end: usize,
        budget: &mut Budget,
    ) -> Result<Vec<Option<Range>>, Error> {
        let bytes = self
            .groups
            .len()
            .checked_mul(size_of::<Option<Range>>())
            .ok_or_else(exhausted)?;
        budget.charge(bytes)?;
        let mut result = Vec::new();
        if result.try_reserve_exact(self.groups.len()).is_err() {
            budget.release(bytes);
            return Err(exhausted());
        }
        result.extend(self.groups.iter().map(|group| group.last().copied()));
        result[0] = Some((start, end));
        Ok(result)
    }

    fn reserve_group(&mut self, slot: usize, budget: &mut Budget) -> Result<(), Error> {
        let group = &mut self.groups[slot];
        if group.len() < group.capacity() {
            return Ok(());
        }
        let previous = group.capacity();
        let target = grown_capacity(previous, group.len())?;
        let requested = target
            .checked_sub(previous)
            .and_then(|capacity| capacity.checked_mul(size_of::<Range>()))
            .ok_or_else(exhausted)?;
        budget.charge(requested)?;
        if group.try_reserve_exact(target - group.len()).is_err() {
            budget.release(requested);
            return Err(exhausted());
        }
        let allocated = group
            .capacity()
            .checked_sub(previous)
            .and_then(|capacity| capacity.checked_mul(size_of::<Range>()))
            .ok_or_else(exhausted)?;
        if allocated > requested {
            if budget.charge(allocated - requested).is_err() {
                self.allocated_bytes += requested;
                return Err(exhausted());
            }
        } else {
            budget.release(requested - allocated);
        }
        self.allocated_bytes += allocated;
        Ok(())
    }

    fn reserve_trail(&mut self, budget: &mut Budget) -> Result<(), Error> {
        if self.trail.len() < self.trail.capacity() {
            return Ok(());
        }
        let previous = self.trail.capacity();
        let target = grown_capacity(previous, self.trail.len())?;
        let requested = target
            .checked_sub(previous)
            .and_then(|capacity| capacity.checked_mul(size_of::<CaptureChange>()))
            .ok_or_else(exhausted)?;
        budget.charge(requested)?;
        if self
            .trail
            .try_reserve_exact(target - self.trail.len())
            .is_err()
        {
            budget.release(requested);
            return Err(exhausted());
        }
        let allocated = self
            .trail
            .capacity()
            .checked_sub(previous)
            .and_then(|capacity| capacity.checked_mul(size_of::<CaptureChange>()))
            .ok_or_else(exhausted)?;
        if allocated > requested {
            if budget.charge(allocated - requested).is_err() {
                self.allocated_bytes += requested;
                return Err(exhausted());
            }
        } else {
            budget.release(requested - allocated);
        }
        self.allocated_bytes += allocated;
        Ok(())
    }
}

impl Program {
    fn run(
        &self,
        text: &str,
        mut state: State,
        captures: &mut CaptureState,
        backrefs: &mut BackrefCache,
        budget: &mut Budget,
        context: (usize, usize),
    ) -> Result<Option<State>, Error> {
        let (depth, g_anchor) = context;
        if depth > 128 {
            return Err(exhausted());
        }
        state.pc = 0;
        let entry_mark = captures.mark();
        let frame_bytes = state
            .active_bytes()
            .checked_add(size_of::<Vec<Backtrack>>())
            .ok_or_else(exhausted)?;
        budget.charge(frame_bytes)?;
        let mut stack = Vec::new();
        let mut stack_bytes = 0;
        let result = (|| loop {
            budget.steps = budget.steps.checked_sub(1).ok_or_else(exhausted)?;
            let Some(op) = self.code.get(state.pc) else {
                return Ok(Some(state));
            };
            state.pc += 1;
            let matched = match op {
                Op::Atom(regex, width) => {
                    let start = if self.reverse && *width != 0 {
                        previous(text, state.pos, *width)
                    } else {
                        Some(state.pos)
                    };
                    if let Some(start) = start {
                        let input = fancy_regex::RegexInput::new(text).from_pos(start);
                        let input = if start == g_anchor {
                            input
                        } else {
                            input.continue_from_previous_match_end(false)
                        };
                        if let Some(found) = regex.find_input(input)?.filter(|found| {
                            found.start() == start && (!self.reverse || found.end() == state.pos)
                        }) {
                            state.pos = if self.reverse { start } else { found.end() };
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                Op::Start(index) => {
                    state.starts[*index] = state.pos;
                    true
                }
                Op::Capture(slot, subtract, index) => {
                    let start = state.starts[*index];
                    if let Some(subtract) = subtract {
                        if let Some((_, end)) = captures.last(*subtract) {
                            if !captures.pop(*subtract, budget)? {
                                unreachable!("capture disappeared while matching a balance group");
                            }
                            if let Some(slot) = slot {
                                captures.push(*slot, (end.min(start), end.max(start)), budget)?;
                            }
                            true
                        } else {
                            false
                        }
                    } else if let Some(slot) = slot {
                        captures.push(
                            *slot,
                            (start.min(state.pos), start.max(state.pos)),
                            budget,
                        )?;
                        true
                    } else {
                        unreachable!("capture group has no slot or subtraction target")
                    }
                }
                Op::Backref(slot, casei) => {
                    if let Some((a, b)) = captures.last(*slot) {
                        let value = &text[a..b];
                        budget.charge_backref_work(value.len())?;
                        let start = if self.reverse {
                            previous(text, state.pos, value.chars().count())
                        } else {
                            Some(state.pos)
                        };
                        if let Some(start) = start {
                            let end = if *casei {
                                let (regex, transient_bytes) =
                                    backrefs.get_or_compile((a, b), value, budget)?;
                                let input = if self.reverse {
                                    &text[start..state.pos]
                                } else {
                                    &text[start..]
                                };
                                let result = regex.find(input).map(|found| {
                                    found.filter(|found| {
                                        found.start() == 0
                                            && (!self.reverse || found.end() == input.len())
                                    })
                                });
                                budget.release(transient_bytes);
                                result?.map(|found| start + found.end())
                            } else {
                                text[start..]
                                    .starts_with(value)
                                    .then_some(start + value.len())
                            };
                            if let Some(end) = end.filter(|end| !self.reverse || *end == state.pos)
                            {
                                state.pos = if self.reverse { start } else { end };
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                Op::Exists(slot) => captures.last(*slot).is_some(),
                Op::Split(first, second) => {
                    push_alternative(
                        &mut stack,
                        &state,
                        *second,
                        captures.mark(),
                        &mut stack_bytes,
                        budget,
                    )?;
                    state.pc = *first;
                    true
                }
                Op::Jump(target) => {
                    state.pc = *target;
                    true
                }
                Op::Init(counter) => {
                    state.counters[*counter] = (0, state.pos);
                    true
                }
                Op::Repeat {
                    counter,
                    lo,
                    hi,
                    greedy,
                    end,
                } => {
                    let count = state.counters[*counter].0;
                    if count >= *hi {
                        state.pc = *end;
                    } else if count >= *lo {
                        if *greedy {
                            push_alternative(
                                &mut stack,
                                &state,
                                *end,
                                captures.mark(),
                                &mut stack_bytes,
                                budget,
                            )?;
                        } else {
                            push_alternative(
                                &mut stack,
                                &state,
                                state.pc,
                                captures.mark(),
                                &mut stack_bytes,
                                budget,
                            )?;
                            state.pc = *end;
                        }
                    }
                    true
                }
                Op::Next { counter, head, end } => {
                    let (count, pos) = &mut state.counters[*counter];
                    *count += 1;
                    let Op::Repeat { lo, .. } = self.code[*head] else {
                        unreachable!()
                    };
                    state.pc = if *pos == state.pos && *count >= lo {
                        *end
                    } else {
                        *head
                    };
                    *pos = state.pos;
                    true
                }
                Op::Look(program, positive) => {
                    let pos = state.pos;
                    let pc = state.pc;
                    let mark = captures.mark();
                    let result = program.run(
                        text,
                        state.try_clone()?,
                        captures,
                        backrefs,
                        budget,
                        (depth + 1, g_anchor),
                    )?;
                    if *positive {
                        if let Some(mut result) = result {
                            result.pos = pos;
                            result.pc = pc;
                            state = result;
                            true
                        } else {
                            false
                        }
                    } else if result.is_some() {
                        captures.rollback(mark);
                        false
                    } else {
                        true
                    }
                }
                Op::Atomic(program) => {
                    let pc = state.pc;
                    if let Some(mut result) = program.run(
                        text,
                        state.try_clone()?,
                        captures,
                        backrefs,
                        budget,
                        (depth + 1, g_anchor),
                    )? {
                        result.pc = pc;
                        state = result;
                        true
                    } else {
                        false
                    }
                }
                Op::If(program, yes, no) => {
                    let pos = state.pos;
                    if let Some(mut result) = program.run(
                        text,
                        state.try_clone()?,
                        captures,
                        backrefs,
                        budget,
                        (depth + 1, g_anchor),
                    )? {
                        result.pos = pos;
                        result.pc = *yes;
                        state = result;
                    } else {
                        state.pc = *no;
                    }
                    true
                }
            };
            if !matched {
                let Some(previous) = stack.pop() else {
                    return Ok(None);
                };
                captures.rollback(previous.capture_mark);
                budget.release(previous.state.backtrack_bytes());
                state = previous.state;
            }
        })();
        if !matches!(&result, Ok(Some(_))) {
            captures.rollback(entry_mark);
        }
        let saved_state_bytes = stack
            .iter()
            .map(|frame| frame.state.backtrack_bytes())
            .sum::<usize>();
        budget.release(frame_bytes + stack_bytes + saved_state_bytes);
        result
    }
}

impl State {
    fn active_bytes(&self) -> usize {
        size_of::<Self>()
            + self.starts.len() * size_of::<usize>()
            + self.counters.len() * size_of::<(usize, usize)>()
    }

    fn backtrack_bytes(&self) -> usize {
        self.starts.len() * size_of::<usize>() + self.counters.len() * size_of::<(usize, usize)>()
    }

    fn try_clone(&self) -> Result<Self, Error> {
        let mut starts = Vec::new();
        starts
            .try_reserve_exact(self.starts.len())
            .map_err(|_| exhausted())?;
        starts.extend_from_slice(&self.starts);
        let mut counters = Vec::new();
        counters
            .try_reserve_exact(self.counters.len())
            .map_err(|_| exhausted())?;
        counters.extend_from_slice(&self.counters);
        Ok(Self {
            pc: self.pc,
            pos: self.pos,
            starts,
            counters,
        })
    }
}

fn push_alternative(
    stack: &mut Vec<Backtrack>,
    state: &State,
    pc: usize,
    capture_mark: usize,
    stack_bytes: &mut usize,
    budget: &mut Budget,
) -> Result<(), Error> {
    let state_bytes = state.backtrack_bytes();
    budget.charge(state_bytes)?;
    if stack.len() == stack.capacity() {
        let bytes = size_of::<Backtrack>();
        if let Err(error) = budget.charge(bytes) {
            budget.release(state_bytes);
            return Err(error);
        }
        let previous = stack.capacity();
        if stack.try_reserve_exact(1).is_err() {
            budget.release(bytes + state_bytes);
            return Err(exhausted());
        }
        let allocated = (stack.capacity() - previous) * size_of::<Backtrack>();
        if allocated > bytes {
            if let Err(error) = budget.charge(allocated - bytes) {
                *stack_bytes += bytes;
                budget.release(state_bytes);
                return Err(error);
            }
        } else {
            budget.release(bytes - allocated);
        }
        *stack_bytes += allocated;
    }
    let mut alternative = match state.try_clone() {
        Ok(state) => state,
        Err(error) => {
            budget.release(state_bytes);
            return Err(error);
        }
    };
    alternative.pc = pc;
    stack.push(Backtrack {
        state: alternative,
        capture_mark,
    });
    Ok(())
}

fn previous(text: &str, pos: usize, width: usize) -> Option<usize> {
    if width == 0 {
        Some(pos)
    } else {
        text[..pos]
            .char_indices()
            .rev()
            .nth(width - 1)
            .map(|(offset, _)| offset)
    }
}

enum Node {
    Atom(Regex, usize),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Group(Option<usize>, Option<usize>, usize, Box<Node>),
    Repeat(usize, usize, usize, bool, Box<Node>),
    Look(Box<Node>, LookAround),
    Atomic(Box<Node>),
    Backref(usize, bool),
    Exists(usize),
    Conditional(Box<Node>, Box<Node>, Box<Node>),
}

impl Node {
    fn program(&self, reverse: bool) -> Program {
        let mut program = Program {
            code: Vec::new(),
            reverse,
        };
        self.emit(&mut program);
        program
    }

    fn emit(&self, program: &mut Program) {
        match self {
            Self::Atom(regex, width) => program.code.push(Op::Atom(regex.clone(), *width)),
            Self::Concat(nodes) => {
                if program.reverse {
                    for node in nodes.iter().rev() {
                        node.emit(program);
                    }
                } else {
                    for node in nodes {
                        node.emit(program);
                    }
                }
            }
            Self::Alt(nodes) => {
                let mut jumps = Vec::new();
                for (index, node) in nodes.iter().enumerate() {
                    let split = program.code.len();
                    if index + 1 < nodes.len() {
                        program.code.push(Op::Split(0, 0));
                    }
                    node.emit(program);
                    if index + 1 < nodes.len() {
                        jumps.push(program.code.len());
                        program.code.push(Op::Jump(0));
                        program.code[split] = Op::Split(split + 1, program.code.len());
                    }
                }
                let end = program.code.len();
                for jump in jumps {
                    program.code[jump] = Op::Jump(end);
                }
            }
            Self::Group(slot, subtract, physical, node) => {
                program.code.push(Op::Start(*physical));
                node.emit(program);
                program.code.push(Op::Capture(*slot, *subtract, *physical));
            }
            Self::Backref(slot, casei) => program.code.push(Op::Backref(*slot, *casei)),
            Self::Exists(slot) => program.code.push(Op::Exists(*slot)),
            Self::Repeat(counter, lo, hi, greedy, child) => {
                program.code.push(Op::Init(*counter));
                let head = program.code.len();
                program.code.push(Op::Jump(0));
                child.emit(program);
                let end = program.code.len() + 1;
                program.code.push(Op::Next {
                    counter: *counter,
                    head,
                    end,
                });
                program.code[head] = Op::Repeat {
                    counter: *counter,
                    lo: *lo,
                    hi: *hi,
                    greedy: *greedy,
                    end,
                };
            }
            Self::Look(child, kind) => program.code.push(Op::Look(
                child.program(matches!(
                    kind,
                    LookAround::LookBehind | LookAround::LookBehindNeg
                )),
                matches!(kind, LookAround::LookAhead | LookAround::LookBehind),
            )),
            Self::Atomic(child) => program
                .code
                .push(Op::Atomic(child.program(program.reverse))),
            Self::Conditional(condition, yes, no) => {
                let at = program.code.len();
                program.code.push(Op::Jump(0));
                yes.emit(program);
                let jump = program.code.len();
                program.code.push(Op::Jump(0));
                let otherwise = program.code.len();
                no.emit(program);
                program.code[jump] = Op::Jump(program.code.len());
                program.code[at] = Op::If(condition.program(program.reverse), at + 1, otherwise);
            }
        }
    }
}

struct Compiler<'a> {
    physical_slots: &'a [Option<usize>],
    physical_subtractions: &'a [Option<usize>],
    physical: usize,
    counters: usize,
}

fn build_atom(pattern: &str) -> Result<Regex, Error> {
    RegexBuilder::new(pattern)
        .allow_input_assertion_overrides(true)
        .build()
}

impl Compiler<'_> {
    fn node(&mut self, expr: &Expr) -> Result<Node, Error> {
        Ok(match expr {
            Expr::Concat(nodes) => Node::Concat(
                nodes
                    .iter()
                    .map(|node| self.node(node))
                    .collect::<Result<_, _>>()?,
            ),
            Expr::Alt(nodes) => Node::Alt(
                nodes
                    .iter()
                    .map(|node| self.node(node))
                    .collect::<Result<_, _>>()?,
            ),
            Expr::Group(node) => {
                self.physical += 1;
                let physical = self.physical;
                Node::Group(
                    *self.physical_slots.get(physical).ok_or_else(exhausted)?,
                    *self
                        .physical_subtractions
                        .get(physical)
                        .ok_or_else(exhausted)?,
                    physical,
                    Box::new(self.node(node)?),
                )
            }
            Expr::Repeat {
                child,
                lo,
                hi,
                greedy,
            } => {
                let counter = self.counters;
                self.counters += 1;
                Node::Repeat(counter, *lo, *hi, *greedy, Box::new(self.node(child)?))
            }
            Expr::LookAround(child, kind) => Node::Look(Box::new(self.node(child)?), *kind),
            Expr::AtomicGroup(child) => Node::Atomic(Box::new(self.node(child)?)),
            Expr::Backref { group, casei } => Node::Backref(
                self.physical_slots
                    .get(*group)
                    .copied()
                    .flatten()
                    .ok_or_else(exhausted)?,
                *casei,
            ),
            Expr::BackrefExistsCondition {
                group,
                relative_recursion_level: None,
            } => Node::Exists(
                self.physical_slots
                    .get(*group)
                    .copied()
                    .flatten()
                    .ok_or_else(exhausted)?,
            ),
            Expr::Conditional {
                condition,
                true_branch,
                false_branch,
            } => Node::Conditional(
                Box::new(self.node(condition)?),
                Box::new(self.node(true_branch)?),
                Box::new(self.node(false_branch)?),
            ),
            Expr::ContinueFromPreviousMatchEnd => Node::Atom(build_atom(r"\G")?, 0),
            Expr::Empty => Node::Concat(Vec::new()),
            Expr::Literal { val, casei } => {
                let mut pattern = String::new();
                if *casei {
                    pattern.push_str(&dotnet_case_fragment(val));
                } else {
                    expr.to_str(&mut pattern, 0);
                }
                Node::Atom(build_atom(&pattern)?, val.chars().count())
            }
            Expr::Delegate { inner, casei } => {
                let pattern = if *casei && inner.starts_with('[') {
                    dotnet_case_delegate(inner)?
                } else if *casei {
                    format!("(?i:{inner})")
                } else {
                    inner.clone()
                };
                Node::Atom(build_atom(&pattern)?, 1)
            }
            Expr::Any { .. } | Expr::Assertion(_) => {
                let width = match expr {
                    Expr::Assertion(_) => 0,
                    _ => 1,
                };
                let mut pattern = String::new();
                expr.to_str(&mut pattern, 0);
                Node::Atom(build_atom(&pattern)?, width)
            }
            _ => {
                return Err(Error::CompileError(Box::new(
                    fancy_regex::CompileError::FeatureNotYetSupported(
                        "shared capture with non-.NET regex extension".into(),
                    ),
                )));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_programs_share_memory_budget() {
        let program = Program {
            code: vec![Op::Look(
                Program {
                    code: Vec::new(),
                    reverse: false,
                },
                true,
            )],
            reverse: false,
        };
        let state = State {
            pc: 0,
            pos: 0,
            starts: vec![0; 8 * 1024 * 1024 / size_of::<usize>()],
            counters: Vec::new(),
        };
        let mut budget = Budget {
            steps: 100,
            bytes: 0,
            backref_work: 0,
            limit: MAX_BYTES,
        };
        let mut captures = CaptureState::new(0, &mut budget).unwrap();
        let mut backrefs = BackrefCache::default();
        assert!(matches!(
            program.run("", state, &mut captures, &mut backrefs, &mut budget, (0, 0)),
            Err(Error::RuntimeError(RuntimeError::BacktrackLimitExceeded))
        ));
        budget.release(captures.allocated_bytes);
        assert_eq!(budget.bytes, 0);
    }

    #[test]
    fn capture_history_grows_geometrically_within_the_memory_budget() {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: 0,
            backref_work: 0,
            limit: MAX_BYTES,
        };
        let mut captures = CaptureState::new(1, &mut budget).unwrap();
        let mut group_growths = 0;
        let mut trail_growths = 0;
        let mut group_capacity = 0;
        let mut trail_capacity = 0;
        for index in 0..1024 {
            captures.push(0, (index, index + 1), &mut budget).unwrap();
            if captures.groups[0].capacity() != group_capacity {
                group_capacity = captures.groups[0].capacity();
                group_growths += 1;
            }
            if captures.trail.capacity() != trail_capacity {
                trail_capacity = captures.trail.capacity();
                trail_growths += 1;
            }
        }
        assert!(group_growths <= 12);
        assert!(trail_growths <= 12);
        captures.rollback(0);
        assert!(captures.groups[0].is_empty());
        budget.release(captures.allocated_bytes);
        assert_eq!(budget.bytes, 0);
    }

    #[test]
    fn case_insensitive_backreferences_cache_unicode_patterns() {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: 0,
            backref_work: 0,
            limit: MAX_BYTES,
        };
        let mut cache = BackrefCache::default();
        let (regex, transient) = cache.get_or_compile((0, 1), "k", &mut budget).unwrap();
        assert_eq!(transient, 0);
        assert!(regex.is_match("K").unwrap());
        let allocated = budget.bytes;
        let (cached, transient) = cache.get_or_compile((0, 1), "k", &mut budget).unwrap();
        assert_eq!(transient, 0);
        assert!(cached.is_match("K").unwrap());
        assert_eq!(budget.bytes, allocated);
        assert_eq!(cache.entries.len(), 1);
    }

    #[test]
    fn case_insensitive_backreferences_keep_unicode_folding_in_shared_matches() {
        let regex = SharedRegex::new(
            r"(?i)(k)\k<1>|(z)",
            &[Some(0), Some(1), Some(1)],
            &[None; 3],
            2,
        )
        .unwrap();
        let captures = regex.find("kK", 0, 0).unwrap().unwrap();
        assert_eq!(captures[0], Some((0, "kK".len())));
        assert_eq!(captures[1], Some((0, 1)));
    }

    #[test]
    fn case_insensitive_backreferences_preserve_encoded_utf16_units() {
        let unit = '\u{f0000}';
        let pattern = format!("(?i)({unit})\\k<1>|(.)");
        let regex =
            SharedRegex::new(&pattern, &[Some(0), Some(1), Some(1)], &[None; 3], 2).unwrap();
        let text = format!("{unit}{unit}");
        let captures = regex.find(&text, 0, 0).unwrap().unwrap();
        assert_eq!(captures[0], Some((0, text.len())));
        assert_eq!(captures[1], Some((0, unit.len_utf8())));
    }

    #[test]
    fn backreference_work_budget_rejects_before_pattern_allocation() {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: 0,
            backref_work: MAX_BYTES,
            limit: MAX_BYTES,
        };
        let mut cache = BackrefCache::default();
        assert!(matches!(
            cache.get_or_compile((0, 1), "a", &mut budget),
            Err(Error::RuntimeError(RuntimeError::BacktrackLimitExceeded))
        ));
        assert_eq!(budget.bytes, 0);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn backreference_compilation_respects_live_memory_budget() {
        let mut budget = Budget {
            steps: MAX_STEPS,
            bytes: MAX_BYTES - 1,
            backref_work: 0,
            limit: MAX_BYTES,
        };
        let mut cache = BackrefCache::default();
        assert!(matches!(
            cache.get_or_compile((0, 1), "a", &mut budget),
            Err(Error::RuntimeError(RuntimeError::BacktrackLimitExceeded))
        ));
        assert_eq!(budget.bytes, MAX_BYTES - 1);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn shared_slots_follow_execution_and_backtracking() {
        for (pattern, text, expected) in [
            ("(?:(a)|(b))+", "ba", (1, 2)),
            ("(a(b))", "ab", (0, 2)),
            (r"^(?:(a)|(b))+\k<1>$", "baa", (1, 2)),
            ("(?<=(a(b)))", "ab", (0, 2)),
        ] {
            let regex =
                SharedRegex::new(pattern, &[Some(0), Some(1), Some(1)], &[None; 3], 2).unwrap();
            assert_eq!(
                regex.find(text, 0, 0).unwrap().unwrap()[1],
                Some(expected),
                "{pattern}"
            );
        }
        let regex = SharedRegex::new(
            r"^(?:(a)|(b))+\k<1>$",
            &[Some(0), Some(1), Some(1)],
            &[None; 3],
            2,
        )
        .unwrap();
        assert!(regex.find("bab", 0, 0).unwrap().is_none());
    }
}
