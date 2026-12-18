use std::path::{Path, PathBuf};

use crate::Value;

pub(super) fn text_file_path(
    value: &Value,
    save: bool,
    use_save_folder: bool,
    force_save_folder: bool,
    valid_extensions: &[String],
) -> Option<String> {
    if let Value::Int(slot) = value {
        return (0..=i64::from(i32::MAX)).contains(slot).then(|| {
            let name = format!("txt{slot:02}.txt");
            if use_save_folder || force_save_folder {
                format!("sav/{name}")
            } else {
                name
            }
        });
    }
    let normalized = value.as_string().replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.contains('\0')
        || normalized.split('/').any(|component| component == "..")
    {
        return None;
    }
    let normalized = relative_components(&normalized);
    if normalized.is_empty() {
        return None;
    }
    let path = Path::new(&normalized);
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if valid_extensions
        .iter()
        .any(|candidate| candidate == &extension)
    {
        return Some(path.to_string_lossy().into_owned());
    }
    if !save {
        return None;
    }
    let mut path = PathBuf::from(path);
    path.set_extension("txt");
    Some(path.to_string_lossy().into_owned())
}

pub(super) fn enum_files_path(value: &str) -> Option<String> {
    let normalized = value.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains(':')
        || normalized.contains('\0')
        || normalized.split('/').any(|component| component == "..")
    {
        return None;
    }
    Some(relative_components(&normalized))
}

fn relative_components(path: &str) -> String {
    path.split('/')
        .filter(|component| !component.is_empty() && *component != ".")
        .collect::<Vec<_>>()
        .join("/")
}

pub(super) fn wildcard_match_ignore_ascii_case(pattern: &str, value: &str) -> bool {
    const STAR: u16 = b'*' as u16;
    const QUESTION: u16 = b'?' as u16;

    if matches!(pattern, "" | "*.*") {
        return true;
    }
    let value = value.encode_utf16().collect::<Vec<_>>();
    if pattern
        .encode_utf16()
        .filter(|token| *token != STAR)
        .count()
        > value.len()
    {
        return false;
    }
    let pattern = pattern.encode_utf16().collect::<Vec<_>>();
    let (mut pattern_index, mut value_index) = (0, 0);
    let mut star = None;
    while value_index < value.len() {
        if pattern.get(pattern_index).is_some_and(|token| {
            *token != STAR
                && (*token == QUESTION || utf16_eq_ignore_ascii_case(*token, value[value_index]))
        }) {
            pattern_index += 1;
            value_index += 1;
        } else if pattern.get(pattern_index) == Some(&STAR) {
            pattern_index += 1;
            star = Some((pattern_index, value_index));
        } else if let Some((restart_pattern, restart_value)) = star.as_mut() {
            *restart_value += 1;
            value_index = *restart_value;
            pattern_index = *restart_pattern;
        } else {
            return false;
        }
    }
    pattern[pattern_index..].iter().all(|token| *token == STAR)
}

fn utf16_eq_ignore_ascii_case(left: u16, right: u16) -> bool {
    fn fold(value: u16) -> u16 {
        if value >= b'A' as u16 && value <= b'Z' as u16 {
            value + (b'a' - b'A') as u16
        } else {
            value
        }
    }
    fold(left) == fold(right)
}

pub(super) fn data_file_name<'a>(file_name: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = file_name.len().checked_sub(".dat".len())?;
    if file_name.len() <= prefix.len() + ".dat".len()
        || !file_name.get(..prefix.len())?.eq_ignore_ascii_case(prefix)
        || !file_name.get(suffix..)?.eq_ignore_ascii_case(".dat")
    {
        return None;
    }
    file_name.get(prefix.len()..suffix)
}

#[cfg(test)]
mod tests {
    use super::{
        data_file_name, enum_files_path, text_file_path, wildcard_match_ignore_ascii_case,
    };
    use crate::Value;

    #[test]
    fn wildcard_backtracking_matches_utf16_dynamic_programming() {
        fn reference(pattern: &str, value: &str) -> bool {
            if matches!(pattern, "" | "*.*") {
                return true;
            }
            let value = value.encode_utf16().collect::<Vec<_>>();
            let mut previous = vec![false; value.len() + 1];
            previous[0] = true;
            for token in pattern.encode_utf16() {
                let mut current = vec![false; value.len() + 1];
                if token == b'*' as u16 {
                    current[0] = previous[0];
                }
                for (index, character) in value.iter().enumerate() {
                    current[index + 1] = match token {
                        token if token == b'*' as u16 => previous[index + 1] || current[index],
                        token if token == b'?' as u16 => previous[index],
                        token => {
                            previous[index] && super::utf16_eq_ignore_ascii_case(token, *character)
                        }
                    };
                }
                previous = current;
            }
            previous[value.len()]
        }
        let mut patterns = vec![String::new()];
        for _ in 0..4 {
            let previous = patterns.clone();
            for pattern in previous {
                for token in ['a', 'B', '*', '?', '.'] {
                    patterns.push(format!("{pattern}{token}"));
                }
            }
        }
        for pattern in patterns {
            for value in ["", "a", "ab", "AbA", "*ba", "é", "😀", "a😀b", "a.txt"] {
                assert_eq!(
                    wildcard_match_ignore_ascii_case(&pattern, value),
                    reference(&pattern, value),
                    "{pattern:?} {value:?}"
                );
            }
        }
        assert!(!wildcard_match_ignore_ascii_case(
            &"a".repeat(100_000),
            "short.dat"
        ));
    }

    #[test]
    fn normalizes_text_paths_without_permitting_traversal() {
        let extensions = vec!["txt".into(), "csv".into()];
        assert_eq!(
            text_file_path(&Value::Int(3), false, true, false, &extensions),
            Some("sav/txt03.txt".into())
        );
        assert_eq!(
            text_file_path(
                &Value::String("notes\\entry.csv"),
                false,
                false,
                false,
                &extensions
            ),
            Some("notes/entry.csv".into())
        );
        assert_eq!(
            text_file_path(
                &Value::String("notes/entry"),
                true,
                false,
                false,
                &extensions
            ),
            Some("notes/entry.txt".into())
        );
        for path in ["./notes/entry.csv", "notes/./entry.csv", "notes//entry.csv"] {
            assert_eq!(
                text_file_path(&Value::String(path), false, false, false, &extensions),
                Some("notes/entry.csv".into())
            );
        }
        assert_eq!(
            text_file_path(
                &Value::String("./notes/entry"),
                true,
                false,
                false,
                &extensions
            ),
            Some("notes/entry.txt".into())
        );
        for invalid in [
            "",
            ".",
            "./",
            "/root.txt",
            "C:/root.txt",
            "../root.txt",
            "notes/../root.txt",
            "root\0.txt",
        ] {
            assert_eq!(
                text_file_path(&Value::String(invalid), true, false, false, &extensions),
                None
            );
        }
    }

    #[test]
    fn validates_enum_paths_and_ascii_case_insensitive_patterns() {
        assert_eq!(enum_files_path("sav\\slots"), Some("sav/slots".into()));
        assert_eq!(enum_files_path("sav/./slots"), Some("sav/slots".into()));
        assert_eq!(enum_files_path("./CSV"), Some("CSV".into()));
        assert_eq!(enum_files_path("."), Some(String::new()));
        for invalid in ["/sav", "sav/../CSV", "./../sav", "C:/sav", "sav\0"] {
            assert_eq!(enum_files_path(invalid), None);
        }
        assert!(wildcard_match_ignore_ascii_case("save??.dat", "SAVE01.DAT"));
        assert!(wildcard_match_ignore_ascii_case("*.sav", "global.SAV"));
        assert!(!wildcard_match_ignore_ascii_case("save?.dat", "save01.dat"));
        assert!(wildcard_match_ignore_ascii_case("A?B.txt", "AéB.txt"));
        assert!(!wildcard_match_ignore_ascii_case("A?B.txt", "A😀B.txt"));
        assert!(wildcard_match_ignore_ascii_case("A??B.txt", "A😀B.txt"));
        assert!(!wildcard_match_ignore_ascii_case("A??B.txt", "AéB.txt"));
        for pattern in ["", "*", "*.*"] {
            for name in ["noext", "a.txt", "foo.", ".hidden"] {
                assert!(wildcard_match_ignore_ascii_case(pattern, name));
            }
        }
    }

    #[test]
    fn extracts_only_prefixed_dat_names() {
        assert_eq!(data_file_name("save01.DAT", "save"), Some("01"));
        assert_eq!(data_file_name("chara_0.dat", "chara_"), Some("0"));
        assert_eq!(data_file_name("var_a.dat", "var_"), Some("a"));
        assert_eq!(data_file_name("var_.dat", "var_"), None);
        assert_eq!(data_file_name("other01.dat", "save"), None);
        assert_eq!(data_file_name("save.dat", "save"), None);
    }
}
