use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug)]
pub(super) struct GroupLayout {
    pub backend: String,
    pub numbers: Vec<usize>,
    pub names: HashMap<String, usize>,
    pub slot_to_physical: Vec<usize>,
    pub internal_physical_to_slot: Vec<Option<usize>>,
    pub internal_physical_subtractions: Vec<Option<usize>>,
    pub public_to_internal: Vec<usize>,
    pub internal_slots: usize,
    pub shared: bool,
}

enum Group {
    Unnamed,
    Named(String),
    Synthetic(String),
    Balancing(Option<String>, String),
}

struct Reference {
    start: usize,
    end: usize,
    name: String,
    conditional: bool,
    numeric: bool,
}

pub(super) fn prepare(pattern: &str) -> Result<GroupLayout, String> {
    let bytes = pattern.as_bytes();
    let mut index = 0;
    let mut spacing = false;
    let mut scopes = Vec::new();
    let mut class_depth = 0;
    let mut groups = Vec::new();
    let mut edits = Vec::new();
    let mut references = Vec::new();
    while index < bytes.len() {
        let start = index;
        if bytes[index] == b'\\' {
            index += 1;
            if class_depth == 0 && index < bytes.len() {
                if matches!(bytes[index], b'1'..=b'9') {
                    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                        index += 1;
                    }
                    references.push(Reference {
                        start,
                        end: index,
                        name: pattern[start + 1..index].into(),
                        conditional: false,
                        numeric: true,
                    });
                    continue;
                }
                if bytes[index] == b'k' && matches!(bytes.get(index + 1), Some(b'<' | b'\'')) {
                    let close = if bytes[index + 1] == b'<' { '>' } else { '\'' };
                    let begin = index + 2;
                    let end = begin
                        + pattern[begin..]
                            .find(close)
                            .ok_or("unclosed regex reference")?;
                    references.push(Reference {
                        start,
                        end: end + 1,
                        name: pattern[begin..end].into(),
                        conditional: false,
                        numeric: false,
                    });
                    index = end + 1;
                    continue;
                }
            }
            if index < bytes.len() {
                index += pattern[index..].chars().next().unwrap().len_utf8();
            }
        } else if class_depth != 0 {
            if bytes[index] == b'[' {
                class_depth += 1;
            }
            if bytes[index] == b']' {
                class_depth -= 1;
            }
            index += pattern[index..].chars().next().unwrap().len_utf8();
        } else if bytes[index] == b'[' {
            class_depth = 1;
            index += 1;
        } else if spacing && bytes[index] == b'#' {
            index += pattern[index..].find('\n').unwrap_or(pattern.len() - index);
        } else if pattern[index..].starts_with("(?#") {
            index += pattern[index..].find(')').ok_or("unclosed regex comment")? + 1;
        } else if pattern[index..].starts_with("(?(") && bytes.get(index + 3) != Some(&b'?') {
            let begin = index + 3;
            let end = begin
                + pattern[begin..]
                    .find(')')
                    .ok_or("unclosed regex condition")?;
            if pattern[begin..end].contains(['(', '[', '\\']) {
                scopes.extend([spacing, spacing]);
                index = begin;
                continue;
            }
            references.push(Reference {
                start,
                end: end + 1,
                name: pattern[begin..end].into(),
                conditional: true,
                numeric: false,
            });
            scopes.push(spacing);
            index = end + 1;
        } else if bytes[index] == b'(' {
            if let Some((end, next, scoped)) = flags(pattern, index, spacing) {
                if scoped {
                    scopes.push(spacing);
                }
                spacing = next;
                index = end;
                continue;
            }
            scopes.push(spacing);
            let tail = &pattern[index..];
            let header =
                if tail.starts_with("(?<") && !matches!(bytes.get(index + 3), Some(b'=' | b'!')) {
                    Some((3, '>'))
                } else if tail.starts_with("(?'") {
                    Some((3, '\''))
                } else if tail.starts_with("(?P<") {
                    Some((4, '>'))
                } else {
                    None
                };
            if let Some((offset, close)) = header {
                let begin = index + offset;
                let end = begin
                    + pattern[begin..]
                        .find(close)
                        .ok_or("unclosed regex group name")?;
                let name = &pattern[begin..end];
                if let Some((capture, subtract)) = name.split_once('-') {
                    if subtract.contains('-') || subtract.is_empty() {
                        return Err("invalid balancing regex group name".into());
                    }
                    if !capture.is_empty() {
                        validate_name(capture)?;
                    }
                    if !(subtract.starts_with("__brera_internal_cond_") && subtract.ends_with('$'))
                    {
                        validate_name(subtract)?;
                    }
                    groups.push(Group::Balancing(
                        (!capture.is_empty()).then(|| capture.to_owned()),
                        subtract.to_owned(),
                    ));
                } else if name.starts_with("__brera_internal_cond_") && name.ends_with('$') {
                    groups.push(Group::Synthetic(name.to_owned()));
                } else {
                    validate_name(name)?;
                    groups.push(Group::Named(name.to_owned()));
                }
                edits.push((index, end + 1, "(".to_owned()));
                index = end + 1;
            } else {
                if bytes.get(index + 1) != Some(&b'?') {
                    groups.push(Group::Unnamed);
                }
                index += 1;
            }
        } else if bytes[index] == b')' {
            spacing = scopes.pop().unwrap_or(false);
            index += 1;
        } else {
            index += pattern[index..].chars().next().unwrap().len_utf8();
        }
    }
    let unnamed = groups
        .iter()
        .filter(|group| matches!(group, Group::Unnamed))
        .count();
    let mut numbers = (0..=unnamed).collect::<BTreeSet<_>>();
    for name in groups.iter().filter_map(|group| match group {
        Group::Named(name) | Group::Synthetic(name) | Group::Balancing(Some(name), _) => Some(name),
        Group::Unnamed | Group::Balancing(None, _) => None,
    }) {
        if let Ok(number) = name.parse::<usize>() {
            numbers.insert(number);
        }
    }
    let mut names = HashMap::new();
    let mut synthetic_names = BTreeSet::new();
    let mut next = unnamed + 1;
    let mut assigned_names = HashMap::new();
    for group in &groups {
        let name = match group {
            Group::Named(name) => Some(name),
            Group::Synthetic(_) => None,
            Group::Balancing(Some(name), _) => Some(name),
            Group::Unnamed | Group::Balancing(None, _) => None,
        };
        let Some(name) = name else {
            continue;
        };
        if name.parse::<usize>().is_ok() || assigned_names.contains_key(name) {
            continue;
        }
        while numbers.contains(&next) {
            next += 1;
        }
        assigned_names.insert(name.clone(), next);
        numbers.insert(next);
        next += 1;
    }
    let mut unnamed_index = 0;
    let mut physical_numbers = vec![Some(0)];
    let mut subtraction_names = vec![None];
    for group in groups {
        let (number, subtraction) = match group {
            Group::Unnamed => {
                unnamed_index += 1;
                (Some(unnamed_index), None)
            }
            Group::Named(name) => {
                let number = name
                    .parse::<usize>()
                    .ok()
                    .or_else(|| assigned_names.get(&name).copied())
                    .expect("named regex group was preallocated");
                names.insert(name, number);
                (Some(number), None)
            }
            Group::Synthetic(name) => {
                let number = if let Some(number) = assigned_names.get(&name) {
                    *number
                } else {
                    while numbers.contains(&next) {
                        next += 1;
                    }
                    let number = next;
                    numbers.insert(number);
                    assigned_names.insert(name.clone(), number);
                    next += 1;
                    number
                };
                names.insert(name.clone(), number);
                synthetic_names.insert(name);
                (Some(number), None)
            }
            Group::Balancing(capture, subtract) => {
                let number = capture.map(|name| {
                    let number = name
                        .parse::<usize>()
                        .ok()
                        .or_else(|| assigned_names.get(&name).copied())
                        .expect("named regex group was preallocated");
                    names.insert(name, number);
                    number
                });
                (number, Some(subtract))
            }
        };
        if let Some(number) = number {
            numbers.insert(number);
        }
        physical_numbers.push(number);
        subtraction_names.push(subtraction);
    }
    let numbers = numbers.into_iter().collect::<Vec<_>>();
    let synthetic_numbers = synthetic_names
        .iter()
        .filter_map(|name| names.get(name).copied())
        .collect::<BTreeSet<_>>();
    let public_numbers = numbers
        .iter()
        .copied()
        .filter(|number| !synthetic_numbers.contains(number))
        .collect::<Vec<_>>();
    let internal_physical_to_slot = physical_numbers
        .iter()
        .map(|number| number.map(|number| numbers.binary_search(&number).unwrap()))
        .collect::<Vec<_>>();
    let mut internal_slot_to_physical = vec![usize::MAX; numbers.len()];
    let mut shared = subtraction_names.iter().any(Option::is_some);
    for (physical, slot) in internal_physical_to_slot.iter().enumerate() {
        let Some(slot) = *slot else {
            continue;
        };
        if internal_slot_to_physical[slot] == usize::MAX {
            internal_slot_to_physical[slot] = physical;
        } else {
            shared = true;
        }
    }
    let mut internal_physical_subtractions = vec![None; internal_physical_to_slot.len()];
    for (physical, name) in subtraction_names.into_iter().enumerate().skip(1) {
        let Some(name) = name else {
            continue;
        };
        let number = name
            .parse::<usize>()
            .ok()
            .or_else(|| names.get(&name).copied())
            .ok_or("unknown balancing regex capture name")?;
        let slot = numbers
            .binary_search(&number)
            .map_err(|_| "unknown balancing regex capture number")?;
        if internal_slot_to_physical[slot] == usize::MAX {
            return Err("unknown balancing regex capture".into());
        }
        internal_physical_subtractions[physical] = Some(slot);
    }
    for reference in references {
        if reference.numeric {
            let Ok(number) = reference.name.parse::<usize>() else {
                return Err("unknown regex capture number".into());
            };
            if let Ok(slot) = numbers.binary_search(&number) {
                let physical = internal_slot_to_physical[slot];
                edits.push((reference.start, reference.end, format!(r"\k<{physical}>")));
                continue;
            }
            if let Some(octal) = numeric_octal(&reference.name) {
                edits.push((reference.start, reference.end, octal));
                continue;
            }
            return Err("unknown regex capture number".into());
        }
        if reference.conditional
            && reference.name.parse::<usize>().is_err()
            && !names.contains_key(&reference.name)
        {
            continue;
        }
        let number = reference
            .name
            .parse::<usize>()
            .ok()
            .or_else(|| names.get(&reference.name).copied())
            .ok_or("unknown regex capture name")?;
        let slot = numbers
            .binary_search(&number)
            .map_err(|_| "unknown regex capture number")?;
        let physical = internal_slot_to_physical[slot];
        edits.push((
            reference.start,
            reference.end,
            if reference.conditional {
                format!("(?({physical})")
            } else {
                format!(r"\k<{physical}>")
            },
        ));
    }
    edits.sort_unstable_by_key(|(start, _, _)| *start);
    let mut backend = String::new();
    let mut previous = 0;
    for (start, end, value) in edits {
        backend.push_str(&pattern[previous..start]);
        backend.push_str(&value);
        previous = end;
    }
    backend.push_str(&pattern[previous..]);
    let physical_to_slot = physical_numbers
        .iter()
        .map(|number| {
            number.and_then(|number| {
                (!synthetic_numbers.contains(&number))
                    .then(|| public_numbers.binary_search(&number).unwrap())
            })
        })
        .collect::<Vec<_>>();
    let public_to_internal = public_numbers
        .iter()
        .map(|number| numbers.binary_search(number).unwrap())
        .collect::<Vec<_>>();
    let mut slot_to_physical = vec![usize::MAX; public_numbers.len()];
    for (physical, slot) in physical_to_slot.iter().enumerate() {
        let Some(slot) = *slot else {
            continue;
        };
        if slot_to_physical[slot] == usize::MAX {
            slot_to_physical[slot] = physical;
        } else {
            shared = true;
        }
    }
    names.retain(|name, _| !synthetic_names.contains(name));
    Ok(GroupLayout {
        backend,
        numbers: public_numbers,
        names,
        slot_to_physical,
        internal_physical_to_slot,
        internal_physical_subtractions,
        public_to_internal,
        internal_slots: numbers.len(),
        shared,
    })
}

fn numeric_octal(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    if bytes.len() < 2 || !(b'1'..=b'7').contains(&bytes[0]) {
        return None;
    }
    let mut number = u32::from(bytes[0] - b'0');
    let mut end = 1;
    while end < bytes.len() && end < 3 && (b'0'..=b'7').contains(&bytes[end]) {
        number = (number << 3) | u32::from(bytes[end] - b'0');
        end += 1;
    }
    let mut output = format!(r"\x{{{:x}}}", number & 0xff);
    output.push_str(&value[end..]);
    Some(output)
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        if name.as_bytes().first().is_some_and(|first| *first != b'0')
            && name
                .parse::<u32>()
                .is_ok_and(|number| number > 0 && number <= i32::MAX as u32)
        {
            return Ok(());
        }
        return Err("invalid numeric regex group name".into());
    }
    static NAME: std::sync::OnceLock<fancy_regex::Regex> = std::sync::OnceLock::new();
    if NAME
        .get_or_init(|| {
            fancy_regex::Regex::new(r"\A[\p{L}\p{Mn}\p{Nd}\p{Pc}][\p{L}\p{Mn}\p{Nd}\p{Pc}]*\z")
                .unwrap()
        })
        .is_match(name)
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err("invalid regex group name".into())
    }
}

fn flags(pattern: &str, start: usize, mut spacing: bool) -> Option<(usize, bool, bool)> {
    if !pattern[start..].starts_with("(?") {
        return None;
    }
    let mut enabled = true;
    let mut found = false;
    for (offset, &byte) in pattern.as_bytes()[start + 2..].iter().enumerate() {
        match byte {
            b'-' => enabled = false,
            b'x' => {
                spacing = enabled;
                found = true;
            }
            b'i' | b'm' | b's' => found = true,
            b')' | b':' if found => return Some((start + offset + 3, spacing, byte == b':')),
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allocates_shared_and_sparse_numbers_without_sparse_storage() {
        let shared = prepare("(?<1>a)(b)?").unwrap();
        assert_eq!(shared.numbers, vec![0, 1]);
        assert_eq!(
            shared.internal_physical_to_slot,
            vec![Some(0), Some(1), Some(1)]
        );
        let sparse = prepare(r"(?<7>a)(?<x>b)(c)\k<x>\7").unwrap();
        assert_eq!(sparse.numbers, vec![0, 1, 2, 7]);
        assert_eq!(sparse.backend, r"(a)(b)(c)\k<2>\k<1>");
        assert_eq!(prepare("(?<2147483647>a)").unwrap().numbers.len(), 2);
    }

    #[test]
    fn maps_balancing_groups_without_exposing_synthetic_captures() {
        for pattern in [r"(?<open>a)(?<-open>b)(c)", r"(?'open'a)(?'-open'b)(c)"] {
            let layout = prepare(pattern).unwrap();
            assert_eq!(layout.backend, "(a)(b)(c)");
            assert_eq!(layout.numbers, vec![0, 1, 2]);
            assert_eq!(layout.names.get("open"), Some(&2));
            assert_eq!(
                layout.internal_physical_to_slot,
                vec![Some(0), Some(2), None, Some(1)]
            );
            assert_eq!(
                layout.internal_physical_subtractions,
                vec![None, None, Some(2), None]
            );
            assert_eq!(layout.slot_to_physical, vec![0, 3, 1]);
            assert!(layout.shared);
        }

        let layout = prepare(r"(?<open>a)(?<close-open>b)").unwrap();
        assert_eq!(layout.names.get("close"), Some(&2));
        assert_eq!(
            layout.internal_physical_to_slot,
            vec![Some(0), Some(1), Some(2)]
        );
        assert_eq!(
            layout.internal_physical_subtractions,
            vec![None, None, Some(1)]
        );
    }

    #[test]
    fn rejects_unknown_and_malformed_balancing_groups() {
        for pattern in [
            r"(?<-missing>a)",
            r"(?<name->a)",
            r"(?<name-other-third>a)",
            r"(?<- >a)",
        ] {
            assert!(prepare(pattern).is_err(), "{pattern}");
        }
    }
}
