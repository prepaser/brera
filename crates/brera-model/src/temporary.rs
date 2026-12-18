#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TemporaryKind {
    Select,
    ForEnd,
    ForStep,
    RepeatEnd,
    RepeatStep,
}

impl TemporaryKind {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Select => "__BRERA_SELECT_",
            Self::ForEnd => "__BRERA_FOR_END_",
            Self::ForStep => "__BRERA_FOR_STEP_",
            Self::RepeatEnd => "__BRERA_REPEAT_END_",
            Self::RepeatStep => "__BRERA_REPEAT_STEP_",
        }
    }

    pub fn name(self, owner: u32, index: u32) -> String {
        format!("{}{owner}_{index}", self.prefix())
    }

    pub fn matches_prefix(self, name: &str) -> bool {
        name.starts_with(self.prefix())
    }
}

pub fn temporary_owner(name: &str) -> Option<u32> {
    let name = name.trim_end_matches('\0');
    let suffix = [
        TemporaryKind::Select,
        TemporaryKind::ForEnd,
        TemporaryKind::ForStep,
        TemporaryKind::RepeatEnd,
        TemporaryKind::RepeatStep,
    ]
    .into_iter()
    .find_map(|kind| name.strip_prefix(kind.prefix()))?;
    let (owner, index) = suffix.split_once('_')?;
    if index.is_empty() || !index.bytes().all(|value| value.is_ascii_digit()) {
        return None;
    }
    owner.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_names_preserve_owner_and_collision_suffixes() {
        for kind in [
            TemporaryKind::Select,
            TemporaryKind::ForEnd,
            TemporaryKind::ForStep,
            TemporaryKind::RepeatEnd,
            TemporaryKind::RepeatStep,
        ] {
            let name = kind.name(12, 34);
            assert_eq!(temporary_owner(&name), Some(12));
            assert_eq!(temporary_owner(&(name + "\0\0")), Some(12));
        }
        assert_eq!(temporary_owner("__BRERA_FOR_STEP_12_bad"), None);
        assert_eq!(temporary_owner("__BRERA_FOR_STEP_12_"), None);
    }
}
