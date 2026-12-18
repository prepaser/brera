fn simple_upper(value: char) -> char {
    let mut mapped = value.to_uppercase();
    let first = mapped.next().expect("uppercase mapping is non-empty");
    if mapped.next().is_none() {
        first
    } else {
        value
    }
}

fn invariant_upper(value: char) -> char {
    let point = value as u32;
    match point {
        0x0131 | 0x017f => value,
        0x1f80..=0x1f87 | 0x1f90..=0x1f97 | 0x1fa0..=0x1fa7 => {
            char::from_u32(point + 8).expect("valid invariant uppercase mapping")
        }
        0x1fb3 => '\u{1fbc}',
        0x1fc3 => '\u{1fcc}',
        0x1ff3 => '\u{1ffc}',
        0xa7cf | 0xa7d3 | 0xa7d5 => {
            char::from_u32(point - 1).expect("valid invariant uppercase mapping")
        }
        // .NET's OrdinalIgnoreCase comparer predates this supplementary case
        // mapping, so these code points remain distinct identifier keys.
        0x16ea0..=0x16ed3 => value,
        _ => simple_upper(value),
    }
}

pub fn key(value: &str) -> String {
    key_preserving_whitespace(value.trim())
}

pub fn key_preserving_whitespace(value: &str) -> String {
    value.chars().map(invariant_upper).collect()
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn keeps_non_expanding_identifier_case_distinct() {
        assert_eq!(key("straße"), "STRAßE");
        assert_eq!(key("Straße"), key("straße"));
        assert_ne!(key("Straße"), key("STRASSE"));
        assert_ne!(key("i"), key("ı"));
        assert_eq!(key("σ"), key("Σ"));
        assert_eq!(key("ς"), key("σ"));
        assert_ne!(key("ſ"), key("S"));
        assert_eq!(key("µ"), key("μ"));
        assert_eq!(key("ϐ"), key("β"));
        assert_eq!(key("ᾀ"), key("ᾈ"));
        assert_ne!(key("ᾀ"), key("ἈΙ"));
        assert_ne!(key("\u{16ea0}"), key("\u{16ebb}"));
    }
}
