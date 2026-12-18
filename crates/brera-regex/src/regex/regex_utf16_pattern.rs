use brera_string::EraString;

const SENTINEL: u32 = 0xf0000;
const EXPLICIT_CAPTURE_MARKER: &str = "(?#__brera_internal_explicit_capture)";
pub(super) const MAX_PATTERN_BYTES: usize = 1024 * 1024;

pub(super) fn encode_pattern(pattern: &EraString) -> Result<String, String> {
    let units = pattern.to_utf16();
    let mut parser = Parser {
        units: &units,
        index: 0,
    };
    let mut output = String::new();
    let mut free_spacing = false;
    let mut explicit_capture = false;
    let mut multiline = false;
    let mut groups = Vec::new();
    while let Some(unit) = parser.current() {
        match unit {
            0x5b => output.push_str(&parser.class(0)?),
            0x5c => output.push_str(&parser.escape(false)?.render()),
            0x0c if free_spacing => parser.index += 1,
            0x23 if free_spacing => {
                while parser.current().is_some_and(|value| value != 10) {
                    output.push(char::from_u32(mapped(parser.take())).unwrap());
                }
            }
            0x28 => {
                if parser.tail().starts_with(&[40, 63, 35]) {
                    while let Some(value) = parser.current() {
                        parser.index += 1;
                        output.push(char::from_u32(mapped(value)).unwrap());
                        if value == 41 {
                            break;
                        }
                    }
                } else if parser.tail().starts_with(&[40, 63, 40])
                    && parser.tail().get(3) != Some(&63)
                {
                    if parser.tail()[3..]
                        .iter()
                        .take_while(|&&unit| unit != 41)
                        .any(|&unit| matches!(unit, 40 | 91 | 92))
                    {
                        groups.extend([(free_spacing, explicit_capture, multiline); 2]);
                        output.push_str("(?(");
                        parser.index += 3;
                        continue;
                    }
                    groups.push((free_spacing, explicit_capture, multiline));
                    while let Some(value) = parser.current() {
                        parser.index += 1;
                        output.push(char::from_u32(mapped(value)).unwrap());
                        if value == 41 {
                            break;
                        }
                    }
                } else if let Some(flags) = parser.flags(free_spacing, explicit_capture, multiline)
                {
                    if flags.scoped {
                        groups.push((free_spacing, explicit_capture, multiline));
                    }
                    free_spacing = flags.free_spacing;
                    explicit_capture = flags.explicit_capture;
                    multiline = flags.multiline;
                    output.push_str(&flags.backend);
                    for _ in 0..flags.length {
                        parser.take();
                    }
                } else {
                    groups.push((free_spacing, explicit_capture, multiline));
                    if explicit_capture && parser.units.get(parser.index + 1) != Some(&63) {
                        output.push_str(EXPLICIT_CAPTURE_MARKER);
                        output.push_str("(?:");
                    } else {
                        output.push('(');
                    }
                    parser.index += 1;
                }
            }
            0x29 => {
                if let Some((next_spacing, next_capture, next_multiline)) = groups.pop() {
                    free_spacing = next_spacing;
                    explicit_capture = next_capture;
                    multiline = next_multiline;
                }
                output.push(')');
                parser.index += 1;
            }
            0x24 if !multiline => {
                output.push_str(r"(?=\z|\n\z)");
                parser.index += 1;
            }
            _ => {
                parser.index += 1;
                output.push(char::from_u32(mapped(unit)).unwrap());
            }
        }
        if output.len() > MAX_PATTERN_BYTES {
            return Err("UTF-16 regex pattern exceeds its size limit".into());
        }
    }
    scope_group_options(&rewrite_assertions(&output)?)
}

struct GroupScope {
    start: usize,
    options: u8,
    restores_options: bool,
}

struct ClosedGroup {
    start: usize,
    end: usize,
    spacing: bool,
    reset: String,
}

const CASE_INSENSITIVE: u8 = 1;
const MULTILINE: u8 = 2;
const DOTALL: u8 = 4;
const FREE_SPACING: u8 = 8;

fn option_bit(option: u8) -> u8 {
    match option {
        b'i' => CASE_INSENSITIVE,
        b'm' => MULTILINE,
        b's' => DOTALL,
        b'x' => FREE_SPACING,
        _ => 0,
    }
}

fn update_options(mut options: u8, flags: &str) -> u8 {
    let mut enabled = true;
    for flag in flags.bytes() {
        if flag == b'-' {
            enabled = false;
        } else if enabled {
            options |= option_bit(flag);
        } else {
            options &= !option_bit(flag);
        }
    }
    options
}

fn restore_options(current: u8, previous: u8) -> String {
    let mut enabled = String::new();
    let mut disabled = String::new();
    for option in b"imsx" {
        let bit = option_bit(*option);
        if current & bit != previous & bit {
            if previous & bit != 0 {
                enabled.push(char::from(*option));
            } else {
                disabled.push(char::from(*option));
            }
        }
    }
    if enabled.is_empty() && disabled.is_empty() {
        String::new()
    } else if disabled.is_empty() {
        format!("(?{enabled})")
    } else {
        format!("(?{enabled}-{disabled})")
    }
}

fn group_scopes(pattern: &str) -> Result<Vec<ClosedGroup>, String> {
    let bytes = pattern.as_bytes();
    let mut scopes: Vec<GroupScope> = Vec::new();
    let mut groups = Vec::new();
    let mut options = 0_u8;
    let mut index = 0;
    while index < bytes.len() {
        let spacing = options & FREE_SPACING != 0;
        if spacing && bytes[index] == b'#' {
            index += pattern[index..].find('\n').unwrap_or(pattern.len() - index);
            continue;
        }
        if pattern[index..].starts_with("(?#") {
            index += pattern[index..].find(')').ok_or("unclosed regex comment")? + 1;
            continue;
        }
        if let Some((end, scoped, _)) = spacing_flags(pattern, index, spacing) {
            if scoped {
                scopes.push(GroupScope {
                    start: index,
                    options,
                    restores_options: true,
                });
            }
            options = update_options(options, &pattern[index + 2..end - 1]);
            index = end;
            continue;
        }
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index < bytes.len() {
                    index += pattern[index..].chars().next().unwrap().len_utf8();
                }
            }
            b'[' => {
                let mut depth = 1_usize;
                index += 1;
                while index < bytes.len() && depth > 0 {
                    match bytes[index] {
                        b'\\' => {
                            index += 1;
                            if index < bytes.len() {
                                index += pattern[index..].chars().next().unwrap().len_utf8();
                            }
                        }
                        b'[' => {
                            depth += 1;
                            index += 1;
                        }
                        b']' => {
                            depth -= 1;
                            index += 1;
                        }
                        _ => index += pattern[index..].chars().next().unwrap().len_utf8(),
                    }
                }
            }
            b'(' => {
                let start = index;
                let restores_options = pattern[index..].starts_with("(?:");
                if pattern[index..].starts_with("(?(") {
                    let begin = index + 3;
                    let end = begin
                        + pattern[begin..]
                            .find(')')
                            .ok_or("unclosed regex condition")?;
                    if pattern[begin..end].contains(['(', '[', '\\']) {
                        scopes.push(GroupScope {
                            start,
                            options,
                            restores_options: false,
                        });
                        scopes.push(GroupScope {
                            start: start + 2,
                            options,
                            restores_options: false,
                        });
                        index = begin;
                        continue;
                    }
                    index = end + 1;
                } else {
                    index += 1;
                }
                scopes.push(GroupScope {
                    start,
                    options,
                    restores_options,
                });
            }
            b')' => {
                index += 1;
                if let Some(scope) = scopes.pop() {
                    let reset = if scope.restores_options {
                        String::new()
                    } else {
                        restore_options(options, scope.options)
                    };
                    options = scope.options;
                    groups.push(ClosedGroup {
                        start: scope.start,
                        end: index,
                        spacing: options & FREE_SPACING != 0,
                        reset,
                    });
                }
            }
            _ => index += pattern[index..].chars().next().unwrap().len_utf8(),
        }
    }
    Ok(groups)
}

fn scope_group_options(pattern: &str) -> Result<String, String> {
    let mut resets = group_scopes(pattern)?
        .into_iter()
        .filter(|group| !group.reset.is_empty())
        .map(|group| (group.end - 1, group.reset))
        .collect::<Vec<_>>();
    if resets.is_empty() {
        return Ok(pattern.to_owned());
    }
    resets.sort_unstable_by_key(|(index, _)| *index);
    let mut output = String::with_capacity(pattern.len() + resets.len() * 5);
    let mut previous = 0;
    for (index, insertion) in resets {
        output.push_str(&pattern[previous..index]);
        output.push_str(&insertion);
        previous = index;
    }
    output.push_str(&pattern[previous..]);
    if output.len() > MAX_PATTERN_BYTES {
        return Err("UTF-16 regex pattern exceeds its size limit".into());
    }
    Ok(output)
}

pub(super) fn normalize_single_atom_repeats(pattern: &str) -> Result<String, String> {
    use fancy_regex::Expr;

    let mut edits = Vec::new();
    for group in group_scopes(pattern)? {
        if pattern.as_bytes().get(group.start + 1) == Some(&b'?') {
            continue;
        }
        let (end, quantifier) = quantifier_end(pattern, group.end, group.spacing);
        let Some((minimum @ (0 | 1), None, true)) = quantifier else {
            continue;
        };
        let text = &pattern[group.start..group.end];
        if text
            .match_indices("(?")
            .any(|(index, _)| !text[index..].starts_with("(?:"))
        {
            continue;
        }
        let contextual = group.spacing.then(|| format!("(?x){text}"));
        let Ok(tree) = Expr::parse_tree(contextual.as_deref().unwrap_or(text)) else {
            continue;
        };
        let Expr::Group(expression) = tree.expr else {
            continue;
        };
        let Expr::Repeat {
            child,
            lo: 0,
            hi,
            greedy: true,
        } = expression.as_ref()
        else {
            continue;
        };
        if *hi == 0 || !deterministic_repeat_atom(child) {
            continue;
        }
        let mut atom = String::new();
        child.to_str(&mut atom, 3);
        let alternative = if minimum == 0 { "|" } else { "" };
        edits.push((
            group.start,
            end,
            format!("(?:(?:{atom})*{text}{alternative})"),
        ));
    }
    if edits.is_empty() {
        return Ok(pattern.to_owned());
    }
    edits.sort_unstable_by_key(|(start, _, _)| *start);
    let mut output = String::new();
    let mut previous = 0;
    for (start, end, replacement) in edits {
        if start < previous {
            continue;
        }
        output.push_str(&pattern[previous..start]);
        output.push_str(&replacement);
        previous = end;
    }
    output.push_str(&pattern[previous..]);
    if output.len() > MAX_PATTERN_BYTES {
        return Err("UTF-16 regex pattern exceeds its size limit".into());
    }
    Ok(output)
}

fn deterministic_repeat_atom(expr: &fancy_regex::Expr) -> bool {
    use fancy_regex::Expr;

    match expr {
        Expr::Literal { val, casei: false } => !val.is_empty(),
        Expr::Any { .. } | Expr::Delegate { casei: false, .. } => true,
        Expr::Concat(nodes) => !nodes.is_empty() && nodes.iter().all(deterministic_repeat_atom),
        Expr::Alt(nodes) => {
            let mut values = std::collections::HashSet::new();
            let mut length = None;
            !nodes.is_empty()
                && nodes.iter().all(|node| {
                    let Some(value) = literal_repeat_atom(node) else {
                        return false;
                    };
                    let current = value.chars().count();
                    let expected = *length.get_or_insert(current);
                    current != 0 && current == expected && values.insert(value)
                })
        }
        _ => false,
    }
}

fn literal_repeat_atom(expr: &fancy_regex::Expr) -> Option<String> {
    use fancy_regex::Expr;

    match expr {
        Expr::Literal { val, casei: false } => Some(val.clone()),
        Expr::Concat(nodes) => nodes.iter().try_fold(String::new(), |mut text, node| {
            text.push_str(&literal_repeat_atom(node)?);
            Some(text)
        }),
        _ => None,
    }
}

pub(super) fn normalize_standalone_nullable_repeat(pattern: &str) -> Option<String> {
    use fancy_regex::Expr;

    let tree = Expr::parse_tree(pattern).ok()?;
    let Expr::Repeat {
        child,
        lo: 0 | 1,
        hi: usize::MAX,
        greedy: true,
    } = tree.expr
    else {
        return None;
    };
    let Expr::Alt(branches) = child.as_ref() else {
        return None;
    };
    let Expr::Repeat {
        child,
        lo: 0,
        hi,
        greedy: true,
    } = branches.first()?
    else {
        return None;
    };
    if *hi == 0 || !deterministic_repeat_atom(child) {
        return None;
    }
    let mut atom = String::new();
    child.to_str(&mut atom, 3);
    Some(format!("(?:{atom})*"))
}

enum Atom {
    Unit(u16),
    Syntax(String),
}

impl Atom {
    fn render(&self) -> String {
        match self {
            Self::Unit(unit) => escape_scalar(mapped(*unit)),
            Self::Syntax(value) => value.clone(),
        }
    }
}

struct Parser<'a> {
    units: &'a [u16],
    index: usize,
}

impl Parser<'_> {
    fn tail(&self) -> &[u16] {
        &self.units[self.index..]
    }
    fn current(&self) -> Option<u16> {
        self.units.get(self.index).copied()
    }
    fn take(&mut self) -> u16 {
        let unit = self.units[self.index];
        self.index += 1;
        unit
    }

    fn flags(
        &self,
        current_spacing: bool,
        current_capture: bool,
        current_multiline: bool,
    ) -> Option<Flags> {
        if !self.tail().starts_with(&[40, 63]) {
            return None;
        }
        let mut free_spacing = current_spacing;
        let mut explicit_capture = current_capture;
        let mut multiline = current_multiline;
        let mut enabled = true;
        let mut found = false;
        for (index, &unit) in self.tail().iter().enumerate().skip(2) {
            match unit {
                45 => {
                    if !enabled {
                        return None;
                    }
                    enabled = false;
                }
                120 => {
                    free_spacing = enabled;
                    found = true;
                }
                110 => {
                    explicit_capture = enabled;
                    found = true;
                }
                105 | 109 | 115 => {
                    if unit == 109 {
                        multiline = enabled;
                    }
                    found = true;
                }
                41 | 58 if found => {
                    let mut enabled_flags = String::new();
                    let mut disabled_flags = String::new();
                    let mut disabled = false;
                    for &flag in &self.tail()[2..index] {
                        if flag == 45 {
                            disabled = true;
                        } else if flag != 110 {
                            let character = char::from_u32(u32::from(flag)).unwrap();
                            if disabled {
                                disabled_flags.push(character);
                            } else {
                                enabled_flags.push(character);
                            }
                        }
                    }
                    let options = if disabled_flags.is_empty() {
                        enabled_flags
                    } else {
                        format!("{enabled_flags}-{disabled_flags}")
                    };
                    let backend = if unit == 58 {
                        if options.is_empty() {
                            "(?:".into()
                        } else {
                            format!("(?{options}:")
                        }
                    } else if options.is_empty() {
                        String::new()
                    } else {
                        format!("(?{options})")
                    };
                    return Some(Flags {
                        length: index + 1,
                        free_spacing,
                        explicit_capture,
                        multiline,
                        scoped: unit == 58,
                        backend,
                    });
                }
                _ => return None,
            }
        }
        None
    }
}

struct Flags {
    length: usize,
    free_spacing: bool,
    explicit_capture: bool,
    multiline: bool,
    scoped: bool,
    backend: String,
}

fn rewrite_assertions(pattern: &str) -> Result<String, String> {
    let mut markers = 0;
    let mut captures = ConditionCaptures::default();
    let mut rewritten = rewrite_segment(pattern, &mut markers, false, &mut captures)?;
    if captures.ghosts != 0 {
        rewritten = format!("(?:{rewritten}){}", "((?!))?".repeat(captures.ghosts));
    }
    if rewritten.len() > MAX_PATTERN_BYTES {
        return Err("UTF-16 regex pattern exceeds its size limit".into());
    }
    Ok(rewritten)
}

#[derive(Default)]
struct ConditionCaptures {
    pending: bool,
    ghosts: usize,
    explicit_capture_pending: bool,
}

fn rewrite_segment(
    pattern: &str,
    markers: &mut usize,
    mut free_spacing: bool,
    captures: &mut ConditionCaptures,
) -> Result<String, String> {
    let mut output = String::new();
    let mut index = 0;
    let mut scopes = Vec::new();
    while index < pattern.len() {
        if free_spacing && pattern.as_bytes()[index] == b'#' {
            let start = index;
            while index < pattern.len() && pattern.as_bytes()[index] != b'\n' {
                index += pattern[index..].chars().next().unwrap().len_utf8();
            }
            output.push_str(&pattern[start..index]);
            if index == pattern.len() {
                output.push('\n');
            }
            continue;
        }
        if pattern[index..].starts_with("(?#") {
            if captures.pending && pattern[index..].starts_with(EXPLICIT_CAPTURE_MARKER) {
                captures.explicit_capture_pending = true;
            }
            let end = index + pattern[index..].find(')').ok_or("unclosed regex comment")? + 1;
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if let Some((end, scoped, next_spacing)) = spacing_flags(pattern, index, free_spacing) {
            output.push_str(&pattern[index..end]);
            if scoped {
                scopes.push((free_spacing, true, false));
            }
            free_spacing = next_spacing;
            index = end;
            continue;
        }
        if pattern.as_bytes()[index] == b'\\' {
            let end = index
                + 1
                + pattern[index + 1..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
            output.push_str(&pattern[index..end.min(pattern.len())]);
            index = end.min(pattern.len());
            continue;
        }
        if pattern.as_bytes()[index] == b'[' {
            let end = class_end(pattern, index)?;
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if is_assertion_conditional(pattern, index) {
            let condition_start = index + 2;
            let condition_end = group_end(pattern, condition_start, free_spacing)?;
            let outer_end = group_end(pattern, index, free_spacing)?;
            let branches_start = condition_end;
            let (yes_end, no_start, no_spacing) =
                split_conditional(pattern, branches_start, outer_end - 1, free_spacing);
            captures.pending = true;
            let condition = rewrite_segment(
                &pattern[condition_start..condition_end],
                markers,
                free_spacing,
                captures,
            )?;
            let yes = rewrite_segment(
                &pattern[branches_start..yes_end],
                markers,
                free_spacing,
                captures,
            )?;
            let no = rewrite_segment(
                &pattern[no_start..outer_end - 1],
                markers,
                no_spacing,
                captures,
            )?;
            let marker = format!("__brera_internal_cond_{markers}$");
            *markers += 1;
            let mut generated = String::new();
            generated.push_str("(?>(?<-");
            generated.push_str(&marker);
            generated.push_str(">)?)");
            generated.push_str("(?>(?<");
            generated.push_str(&marker);
            generated.push('>');
            generated.push_str(&condition);
            generated.push_str(")|)(?(");
            generated.push_str(&marker);
            generated.push(')');
            generated.push_str(&yes);
            generated.push('|');
            generated.push_str(&no);
            generated.push(')');
            let (quantified_end, quantifier) = quantifier_end(pattern, outer_end, free_spacing);
            if quantifier.is_some() {
                output.push_str("(?:");
                output.push_str(&generated);
                output.push(')');
                output.push_str(&pattern[outer_end..quantified_end]);
                index = quantified_end;
            } else {
                output.push_str(&generated);
                index = outer_end;
            }
            continue;
        }
        if is_lookaround(pattern, index) {
            if let Some((_, _, contains_assertion)) = scopes.last_mut() {
                *contains_assertion = true;
            }
            let end = group_end(pattern, index, free_spacing)?;
            let header =
                if pattern[index..].starts_with("(?<=") || pattern[index..].starts_with("(?<!") {
                    4
                } else {
                    3
                };
            let inner = rewrite_segment(
                &pattern[index + header..end - 1],
                markers,
                free_spacing,
                captures,
            )?;
            let mut body = String::new();
            body.push_str(&pattern[index..index + header]);
            body.push_str(&inner);
            body.push(')');
            let (quantified_end, quantifier) = quantifier_end(pattern, end, free_spacing);
            if quantifier.is_some() {
                output.push_str("(?:");
                output.push_str(&body);
                output.push_str("|(?!)");
                output.push(')');
                output.push_str(&pattern[end..quantified_end]);
                index = quantified_end;
                continue;
            }
            output.push_str(&body);
            index = end;
            continue;
        }
        if pattern.as_bytes()[index] == b'(' {
            scopes.push((free_spacing, pattern[index..].starts_with("(?:"), false));
            if pattern[index..].starts_with("(?:") && captures.explicit_capture_pending {
                captures.explicit_capture_pending = false;
                captures.pending = false;
            }
            if captures.pending && pattern.as_bytes().get(index + 1) != Some(&b'?') {
                captures.pending = false;
                captures.ghosts += 1;
                output.push_str("(?:");
            } else {
                output.push('(');
            }
            index += 1;
            continue;
        }
        if pattern.as_bytes()[index] == b')' {
            if let Some((previous, noncapturing, contains_assertion)) = scopes.pop() {
                if noncapturing
                    && contains_assertion
                    && quantifier_end(pattern, index + 1, previous).1.is_some()
                {
                    output.push_str("|(?!)");
                }
                if contains_assertion
                    && let Some((_, _, parent_contains_assertion)) = scopes.last_mut()
                {
                    *parent_contains_assertion = true;
                }
                free_spacing = previous;
            }
            output.push(')');
            index += 1;
            continue;
        }
        let character = pattern[index..].chars().next().unwrap();
        output.push(character);
        index += character.len_utf8();
    }
    Ok(output)
}

fn spacing_flags(pattern: &str, index: usize, current: bool) -> Option<(usize, bool, bool)> {
    if !pattern[index..].starts_with("(?") {
        return None;
    }
    let bytes = pattern.as_bytes();
    let mut enabled = true;
    let mut found = false;
    let mut spacing = current;
    let mut cursor = index + 2;
    while let Some(&flag) = bytes.get(cursor) {
        match flag {
            b'-' => enabled = false,
            b'x' => {
                spacing = enabled;
                found = true;
            }
            b'i' | b'm' | b'n' | b's' => found = true,
            b')' | b':' if found => return Some((cursor + 1, flag == b':', spacing)),
            _ => return None,
        }
        cursor += 1;
    }
    None
}

fn is_assertion_conditional(pattern: &str, index: usize) -> bool {
    if !pattern[index..].starts_with("(?(?") {
        return false;
    }
    let tail = &pattern[index + 4..];
    tail.starts_with('=') || tail.starts_with('!') || tail.starts_with('<')
}

fn is_lookaround(pattern: &str, index: usize) -> bool {
    pattern[index..].starts_with("(?=")
        || pattern[index..].starts_with("(?!")
        || pattern[index..].starts_with("(?<=")
        || pattern[index..].starts_with("(?<!")
}

fn class_end(pattern: &str, start: usize) -> Result<usize, String> {
    let bytes = pattern.as_bytes();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index < bytes.len() {
                    index += pattern[index..].chars().next().unwrap().len_utf8();
                }
            }
            b']' => return Ok(index + 1),
            _ => index += pattern[index..].chars().next().unwrap().len_utf8(),
        }
    }
    Err("unclosed regex character class".into())
}

fn group_end(pattern: &str, start: usize, mut free_spacing: bool) -> Result<usize, String> {
    let bytes = pattern.as_bytes();
    if bytes.get(start) != Some(&b'(') {
        return Err("invalid regex group".into());
    }
    let mut depth = 0;
    let mut scopes = Vec::new();
    let mut index = start;
    while index < bytes.len() {
        if free_spacing && bytes[index] == b'#' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += pattern[index..].chars().next().unwrap().len_utf8();
            }
            continue;
        }
        if pattern[index..].starts_with("(?#") {
            index = index + pattern[index..].find(')').ok_or("unclosed regex comment")? + 1;
            continue;
        }
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index < bytes.len() {
                    index += pattern[index..].chars().next().unwrap().len_utf8();
                }
            }
            b'[' => index = class_end(pattern, index)?,
            b'(' => {
                let previous = free_spacing;
                let flags = spacing_flags(pattern, index, free_spacing);
                if let Some((_, _, next_spacing)) = flags {
                    free_spacing = next_spacing;
                }
                scopes.push(match flags {
                    Some((_, true, _)) | None => Some(previous),
                    Some((_, false, _)) => None,
                });
                depth += 1;
                index += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index + 1);
                }
                if let Some(Some(previous)) = scopes.pop() {
                    free_spacing = previous;
                }
                index += 1;
            }
            _ => index += pattern[index..].chars().next().unwrap().len_utf8(),
        }
    }
    Err("unclosed regex group".into())
}

fn split_conditional(
    pattern: &str,
    start: usize,
    end: usize,
    mut free_spacing: bool,
) -> (usize, usize, bool) {
    let bytes = pattern.as_bytes();
    let mut depth = 0;
    let mut scopes = Vec::new();
    let mut index = start;
    while index < end {
        if free_spacing && bytes[index] == b'#' {
            while index < end && bytes[index] != b'\n' {
                index += pattern[index..].chars().next().unwrap().len_utf8();
            }
            continue;
        }
        if pattern[index..].starts_with("(?#") {
            index = index
                + pattern[index..end]
                    .find(')')
                    .map_or(end - index, |offset| offset + 1);
            continue;
        }
        match bytes[index] {
            b'\\' => {
                index += 1;
                if index < end {
                    index += pattern[index..].chars().next().unwrap().len_utf8();
                }
            }
            b'[' => index = class_end(pattern, index).unwrap_or(end),
            b'(' => {
                let previous = free_spacing;
                let flags = spacing_flags(pattern, index, free_spacing);
                if let Some((_, _, next_spacing)) = flags {
                    free_spacing = next_spacing;
                }
                scopes.push(match flags {
                    Some((_, true, _)) | None => Some(previous),
                    Some((_, false, _)) => None,
                });
                depth += 1;
                index += 1;
            }
            b')' => {
                depth -= 1;
                if let Some(Some(previous)) = scopes.pop() {
                    free_spacing = previous;
                }
                index += 1;
            }
            b'|' if depth == 0 => return (index, index + 1, free_spacing),
            _ => index += pattern[index..].chars().next().unwrap().len_utf8(),
        }
    }
    (end, end, free_spacing)
}

fn quantifier_end(
    pattern: &str,
    start: usize,
    free_spacing: bool,
) -> (usize, Option<(usize, Option<usize>, bool)>) {
    let bytes = pattern.as_bytes();
    let mut start = start;
    if free_spacing {
        loop {
            while bytes
                .get(start)
                .is_some_and(|value| value.is_ascii_whitespace())
            {
                start += 1;
            }
            if bytes.get(start) != Some(&b'#') {
                break;
            }
            while bytes.get(start).is_some_and(|value| *value != b'\n') {
                start += 1;
            }
        }
    }
    let Some(&character) = bytes.get(start) else {
        return (start, None);
    };
    let (end, minimum, maximum) = match character {
        b'?' => (start + 1, 0, Some(1)),
        b'*' => (start + 1, 0, None),
        b'+' => (start + 1, 1, None),
        b'{' => {
            let mut cursor = start + 1;
            let begin = cursor;
            while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
                cursor += 1;
            }
            if cursor == begin {
                return (start, None);
            }
            let first = pattern[begin..cursor].parse().unwrap_or(usize::MAX);
            if bytes.get(cursor) == Some(&b'}') {
                (cursor + 1, first, Some(first))
            } else if bytes.get(cursor) == Some(&b',') {
                cursor += 1;
                let second_start = cursor;
                while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
                    cursor += 1;
                }
                if bytes.get(cursor) != Some(&b'}') {
                    return (start, None);
                }
                let maximum = if cursor == second_start {
                    None
                } else {
                    Some(pattern[second_start..cursor].parse().unwrap_or(usize::MAX))
                };
                if maximum.is_some_and(|maximum| maximum < first) {
                    return (start, None);
                }
                (cursor + 1, first, maximum)
            } else {
                return (start, None);
            }
        }
        _ => return (start, None),
    };
    let lazy = bytes.get(end) == Some(&b'?');
    (end + usize::from(lazy), Some((minimum, maximum, !lazy)))
}

impl Parser<'_> {
    fn class(&mut self, depth: usize) -> Result<String, String> {
        if depth > 128 {
            return Err("UTF-16 regex character class nesting exceeds its limit".into());
        }
        self.index += 1;
        let mut output = String::from("[");
        let mut has_items = false;
        if self.current() == Some(94) {
            output.push('^');
            self.index += 1;
        }
        if self.current() == Some(93) {
            output.push_str(r"\x{5d}");
            self.index += 1;
            has_items = true;
        }
        while let Some(unit) = self.current() {
            if unit == 93 {
                self.index += 1;
                output.push(']');
                return Ok(output);
            }
            if unit == 45 && self.units.get(self.index + 1) == Some(&91) && has_items {
                self.index += 1;
                let subtraction = self.class(depth + 1)?;
                if self.current() != Some(93) {
                    return Err("regex class subtraction must be the final class element".into());
                }
                self.index += 1;
                output.push(']');
                let result = format!("[{output}&&[^{subtraction}]]");
                if result.len() > MAX_PATTERN_BYTES {
                    return Err("UTF-16 regex pattern exceeds its size limit".into());
                }
                return Ok(result);
            }
            let atom = self.class_atom()?;
            if let Atom::Unit(start) = atom {
                if self.current() == Some(45)
                    && self
                        .units
                        .get(self.index + 1)
                        .is_some_and(|&end| end != 93 && end != 91)
                {
                    self.index += 1;
                    let Atom::Unit(end) = self.class_atom()? else {
                        return Err("regex range endpoint must be a character".into());
                    };
                    if start > end {
                        return Err("regex character range is reversed".into());
                    }
                    append_range(&mut output, start, end);
                } else {
                    output.push_str(&escape_scalar(mapped(start)));
                }
            } else {
                output.push_str(&atom.render());
            }
            has_items = true;
            if output.len() > MAX_PATTERN_BYTES {
                return Err("UTF-16 regex pattern exceeds its size limit".into());
            }
        }
        Err("unclosed regex character class".into())
    }

    fn class_atom(&mut self) -> Result<Atom, String> {
        if self.current() == Some(92) {
            self.escape(true)
        } else if self.current().is_some() {
            Ok(Atom::Unit(self.take()))
        } else {
            Err("missing regex character class operand".into())
        }
    }

    fn escape(&mut self, in_class: bool) -> Result<Atom, String> {
        self.index += 1;
        let Some(code) = self.current() else {
            return Err("trailing regex escape".into());
        };
        self.index += 1;
        match code {
            119 => Ok(Atom::Syntax(DOTNET_WORD_CLASS.into())),
            87 => Ok(Atom::Syntax(DOTNET_NONWORD_CLASS.into())),
            117 => Ok(Atom::Unit(self.hex(4)?)),
            120 => Ok(Atom::Unit(self.hex(2)?)),
            112 | 80 if self.current() == Some(123) => {
                self.index += 1;
                let start = self.index;
                while self.current().is_some_and(|unit| unit != 125) {
                    self.index += 1;
                }
                if self.current().is_none() {
                    return Err("unclosed regex Unicode property".into());
                }
                let name = String::from_utf16(&self.units[start..self.index])
                    .map_err(|_| "invalid regex Unicode property")?;
                self.index += 1;
                Ok(Atom::Syntax(property(&name, code == 80)?))
            }
            98 if in_class => Ok(Atom::Unit(8)),
            110 => Ok(Atom::Unit(10)),
            114 => Ok(Atom::Unit(13)),
            116 => Ok(Atom::Unit(9)),
            102 => Ok(Atom::Unit(12)),
            97 => Ok(Atom::Unit(7)),
            101 => Ok(Atom::Unit(27)),
            92 => Ok(Atom::Unit(92)),
            48 => Ok(Atom::Unit(self.octal(code)?)),
            49..=55 if in_class => Ok(Atom::Unit(self.octal(code)?)),
            99 => Ok(Atom::Unit(self.control()?)),
            98 if !in_class => Ok(Atom::Syntax(dotnet_boundary(false))),
            66 if !in_class => Ok(Atom::Syntax(dotnet_boundary(true))),
            _ if in_class
                && !char::from_u32(u32::from(code)).is_some_and(char::is_alphanumeric) =>
            {
                Ok(Atom::Unit(code))
            }
            _ => Ok(Atom::Syntax(format!(
                "\\{}",
                char::from_u32(mapped(code)).unwrap()
            ))),
        }
    }

    fn hex(&mut self, count: usize) -> Result<u16, String> {
        let mut value = 0_u16;
        for _ in 0..count {
            let digit = self
                .current()
                .and_then(|unit| char::from_u32(u32::from(unit)))
                .and_then(|value| value.to_digit(16));
            let Some(digit) = digit else {
                return Err("invalid regex Unicode escape".into());
            };
            self.index += 1;
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    fn octal(&mut self, first: u16) -> Result<u16, String> {
        let mut value = u32::from(first - b'0' as u16);
        for _ in 1..3 {
            let Some(digit) = self
                .current()
                .filter(|unit| (b'0' as u16..=b'7' as u16).contains(unit))
            else {
                break;
            };
            self.index += 1;
            value = (value << 3) | u32::from(digit - b'0' as u16);
        }
        Ok((value & 0xff) as u16)
    }

    fn control(&mut self) -> Result<u16, String> {
        let Some(unit) = self.current() else {
            return Err("invalid regex control escape".into());
        };
        let upper = match unit {
            0x61..=0x7a => unit - 0x20,
            0x40..=0x5f => unit,
            _ => return Err("invalid regex control escape".into()),
        };
        self.index += 1;
        Ok(upper - u16::from(b'@'))
    }
}

fn mapped(unit: u16) -> u32 {
    if (0xd800..=0xdfff).contains(&unit) {
        SENTINEL + u32::from(unit - 0xd800)
    } else {
        u32::from(unit)
    }
}

fn escape_scalar(value: u32) -> String {
    format!("\\x{{{value:x}}}")
}

fn append_range(output: &mut String, start: u16, end: u16) {
    for (low, high) in [(0, 0xd7ff), (0xd800, 0xdfff), (0xe000, 0xffff)] {
        let first = start.max(low);
        let last = end.min(high);
        if first > last {
            continue;
        }
        output.push_str(&escape_scalar(mapped(first)));
        if first != last {
            output.push('-');
            output.push_str(&escape_scalar(mapped(last)));
        }
    }
}

const DOTNET_WORD_CLASS: &str = r"[\p{Lu}\p{Ll}\p{Lt}\p{Lm}\p{Lo}\p{Mn}\p{Nd}\p{Pc}]";
const DOTNET_NONWORD_CLASS: &str = r"[^\p{Lu}\p{Ll}\p{Lt}\p{Lm}\p{Lo}\p{Mn}\p{Nd}\p{Pc}]";
const DOTNET_BOUNDARY_WORD_CLASS: &str =
    r"[\p{Lu}\p{Ll}\p{Lt}\p{Lm}\p{Lo}\p{Mn}\p{Nd}\p{Pc}\x{200c}\x{200d}]";

fn dotnet_boundary(negate: bool) -> String {
    if negate {
        format!(
            "(?:(?<={word})(?={word})|(?<!{word})(?!{word}))",
            word = DOTNET_BOUNDARY_WORD_CLASS
        )
    } else {
        format!(
            "(?:(?<={word})(?!{word})|(?<!{word})(?={word}))",
            word = DOTNET_BOUNDARY_WORD_CLASS
        )
    }
}

fn property(name: &str, negate: bool) -> Result<String, String> {
    if let Some(block) = super::regex_blocks::class(name) {
        return Ok(format!("[{}{block}]", if negate { "^" } else { "" }));
    }
    if !matches!(
        name,
        "C" | "Cc"
            | "Cf"
            | "Cn"
            | "Co"
            | "Cs"
            | "L"
            | "Ll"
            | "Lm"
            | "Lo"
            | "Lt"
            | "Lu"
            | "M"
            | "Mc"
            | "Me"
            | "Mn"
            | "N"
            | "Nd"
            | "Nl"
            | "No"
            | "P"
            | "Pc"
            | "Pd"
            | "Pe"
            | "Pf"
            | "Pi"
            | "Po"
            | "Ps"
            | "S"
            | "Sc"
            | "Sk"
            | "Sm"
            | "So"
            | "Z"
            | "Zl"
            | "Zp"
            | "Zs"
    ) {
        return Err(format!("unsupported .NET Unicode property: {name}"));
    }
    let surrogates = r"\x{f0000}-\x{f07ff}";
    let contents = match name {
        "Cs" => surrogates.to_owned(),
        "C" => format!(r"[\p{{{name}}}&&[\x{{0}}-\x{{ffff}}]]{surrogates}"),
        _ => format!(r"[\p{{{name}}}&&[\x{{0}}-\x{{ffff}}]]"),
    };
    Ok(format!("[{}{contents}]", if negate { "^" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(source: &[u16], pattern: &str) -> usize {
        let regex = fancy_regex::Regex::new(&encode_pattern(&pattern.into()).unwrap()).unwrap();
        let source: String = source
            .iter()
            .map(|&unit| char::from_u32(mapped(unit)).unwrap())
            .collect();
        regex.find_iter(&source).map(Result::unwrap).count()
    }

    #[test]
    fn maps_surrogate_escapes_ranges_and_categories() {
        assert_eq!(count(&[0xd800], r"\uD800"), 1);
        assert_eq!(
            count(&[0xd7ff, 0xd800, 0xdfff, 0xe000], r"[\uD7FF-\uE000]"),
            4
        );
        assert_eq!(count(&[0xd800], r"\p{Cs}"), 1);
        assert_eq!(count(&[0xd800], r"[\p{Cs}]"), 1);
        assert_eq!(count(&[0xd800], r"\P{Cs}"), 0);
        assert_eq!(count(&[0xd800], r"\p{Co}"), 0);
        assert_eq!(count(&[0xe000], r"\p{Co}"), 1);
        assert_eq!(count(&[0xd800], r"\p{C}"), 1);
        assert_eq!(count(&[0xd800], r"\P{Co}"), 1);
    }

    #[test]
    fn preserves_escaped_backslashes_and_free_spacing_comments() {
        assert_eq!(
            count(&"\\uD800".encode_utf16().collect::<Vec<_>>(), r"\\uD800"),
            1
        );
        assert_eq!(count(&[b'a' as u16], "(?x)# unmatched [ in comment\na"), 1);
        assert_eq!(count(&[b'a' as u16], "(?# unmatched [ in comment)a"), 1);
    }

    #[test]
    fn tracks_combined_spacing_flags_and_comment_boundaries() {
        assert_eq!(count(&[b'a' as u16], "(?ix)# (?= [ in comment\na"), 1);
        assert_eq!(count(&[b'a' as u16], "(?ix)(?=a)?"), 2);
        assert_eq!(count(&[b'a' as u16], "(?=(?x)# comment (\na)"), 1);
        assert_eq!(
            count(&[b'a' as u16], "(?=(?# comment (?= [ in comment )a)"),
            1
        );
        assert_eq!(
            encode_pattern(&"(?x)(?(?=a)a|# ( in comment\n b)".into()).unwrap(),
            "(?x)(?>(?<-__brera_internal_cond_0$>)?)(?>(?<__brera_internal_cond_0$>(?=a))|)(?(__brera_internal_cond_0$)a|# ( in comment\n b)"
        );
    }

    #[test]
    fn rewrites_assertion_conditionals_and_quantifiers() {
        assert_eq!(
            encode_pattern(&"(?(?=a)a|b)".into()).unwrap(),
            "(?>(?<-__brera_internal_cond_0$>)?)(?>(?<__brera_internal_cond_0$>(?=a))|)(?(__brera_internal_cond_0$)a|b)"
        );
        assert_eq!(
            encode_pattern(&"(?=(b))?".into()).unwrap(),
            "(?:(?=(b))|(?!))?"
        );
        assert_eq!(
            encode_pattern(&"(?=b){1}".into()).unwrap(),
            "(?:(?=b)|(?!)){1}"
        );
        assert_eq!(
            encode_pattern(&"(?=(b)){0}".into()).unwrap(),
            "(?:(?=(b))|(?!)){0}"
        );
    }

    #[test]
    fn supports_class_subtraction_and_literal_brackets() {
        let letters: Vec<u16> = "abcde".encode_utf16().collect();
        assert_eq!(count(&letters, r"[a-z-[aeiou]]"), 3);
        assert_eq!(count(&[b'[' as u16], r"[[]"), 1);
        assert_eq!(count(&[b']' as u16], r"[]]"), 1);
        assert_eq!(count(&[b'[' as u16], r"[\[]"), 1);
        assert_eq!(count(&[b']' as u16], r"[\]]"), 1);
        assert_eq!(
            count(
                "abcdeou!".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"[^a-z-[aeiou]]"
            ),
            1
        );
        assert_eq!(
            count(
                "abcdeou".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"[a-z-[aeiou-[o]]]"
            ),
            4
        );
        assert_eq!(
            count(
                "[]^_".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"[\x5b-\x5d]"
            ),
            2
        );
        assert_eq!(count(&[b'a' as u16, b'[' as u16], "[a[]"), 2);
        assert_eq!(count(&letters, "[a-z-[^aeiou]]"), 2);
        assert!(encode_pattern(&"[a-z-[b]c]".into()).is_err());
    }

    #[test]
    fn maps_dotnet_unicode_blocks_without_confusing_scripts() {
        assert_eq!(
            count(
                "aあ한".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"\p{IsBasicLatin}"
            ),
            1
        );
        assert_eq!(
            count(
                "aあ한".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"\p{IsHangulSyllables}"
            ),
            1
        );
        assert_eq!(
            count(
                "aあ한".encode_utf16().collect::<Vec<_>>().as_slice(),
                r"\p{IsCJKUnifiedIdeographs}"
            ),
            0
        );
        assert_eq!(count(&['\u{3099}' as u16], r"\p{IsHiragana}"), 1);
        assert_eq!(count(&['\u{03e2}' as u16], r"\p{IsGreek}"), 1);
        assert_eq!(count(&['\u{1f00}' as u16], r"\p{IsGreek}"), 0);
    }

    #[test]
    fn uses_the_dotnet_word_class_for_boundaries() {
        let source = "a\u{0903}b".encode_utf16().collect::<Vec<_>>();
        assert_eq!(count(&source, r"\b"), 4);
        assert_eq!(count(&source, r"\B"), 0);
        assert_eq!(count(&['\u{20dd}' as u16], r"\b"), 0);
        assert_eq!(count(&['\u{200c}' as u16], r"\b"), 2);
        assert_eq!(count(&[8], r"[\b]"), 1);
        assert_eq!(count(&['A' as u16], r"(?i:\ba\b)"), 1);
        assert!(encode_pattern(&r"\p{IsArabicSupplement}".into()).is_err());
    }

    #[test]
    fn maps_dotnet_octal_and_control_escapes() {
        assert_eq!(count(&[0x20], r"\040"), 1);
        assert_eq!(count(&[0x01], r"\001"), 1);
        assert_eq!(count(&[0x01], r"\cA"), 1);
        assert_eq!(count(&[0x1b], r"\c["), 1);
        assert_eq!(count(&[0x20], r"[\040]"), 1);
    }

    #[test]
    fn rejects_unicode_property_aliases_outside_dotnet() {
        for name in ["Letter", "ASCII", "Any", "Assigned", "Other", "Surrogate"] {
            assert!(
                encode_pattern(&format!(r"\p{{{name}}}").into()).is_err(),
                "{name}"
            );
        }
        for name in ["L", "Lu", "Cs", "IsBasicLatin"] {
            assert!(
                encode_pattern(&format!(r"\p{{{name}}}").into()).is_ok(),
                "{name}"
            );
        }
    }
}
