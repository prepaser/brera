use std::{
    fmt,
    hash::BuildHasher,
    ops::{Deref, DerefMut},
    sync::{Arc, OnceLock},
};

use hashbrown::HashTable;

pub type NameMap<K, V> = foldhash::HashMap<K, V>;

pub struct Interner {
    base: Option<Arc<SharedBase>>,
    values: Vec<String>,
    ids: HashTable<u32>,
    hasher: foldhash::fast::RandomState,
    compatibility_values: OnceLock<Vec<String>>,
}

pub struct InternerTransaction<'a> {
    interner: &'a mut Interner,
    length: usize,
    committed: bool,
}

impl Deref for InternerTransaction<'_> {
    type Target = Interner;

    fn deref(&self) -> &Self::Target {
        self.interner
    }
}

impl DerefMut for InternerTransaction<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.interner
    }
}

impl InternerTransaction<'_> {
    pub fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for InternerTransaction<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.interner.rollback_to(self.length);
        }
    }
}

struct SharedBase {
    program: Arc<crate::Program>,
    pool: SharedPool,
    ids: HashTable<u32>,
}

#[derive(Clone, Copy, Debug)]
enum SharedPool {
    Strings,
    Variables,
}

impl SharedBase {
    fn values(&self) -> &[String] {
        match self.pool {
            SharedPool::Strings => &self.program.strings,
            SharedPool::Variables => &self.program.variables,
        }
    }
}

impl fmt::Debug for SharedBase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SharedBase")
            .field("value_count", &self.values().len())
            .field("id_count", &self.ids.len())
            .finish()
    }
}

impl Clone for Interner {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            values: self.values.clone(),
            ids: self.ids.clone(),
            hasher: self.hasher.clone(),
            compatibility_values: OnceLock::new(),
        }
    }
}

impl fmt::Debug for Interner {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Interner")
            .field("base", &self.base)
            .field("values", &self.values)
            .field("id_count", &self.len())
            .finish()
    }
}

impl Default for Interner {
    fn default() -> Self {
        Self {
            base: None,
            values: Vec::new(),
            ids: HashTable::new(),
            hasher: foldhash::fast::RandomState::default(),
            compatibility_values: OnceLock::new(),
        }
    }
}

impl Interner {
    /// Keeps newly interned values only if the returned transaction is committed.
    pub fn transaction(&mut self) -> InternerTransaction<'_> {
        let length = self.len();
        InternerTransaction {
            interner: self,
            length,
            committed: false,
        }
    }

    fn rollback_to(&mut self, length: usize) {
        if self.len() <= length {
            return;
        }
        let base_len = self.base_len();
        while self.len() > length {
            let value = self
                .values
                .last()
                .expect("transaction only removes additions");
            let hash = self.hasher.hash_one(value);
            let id = (base_len + self.values.len() - 1) as u32;
            let entry = self
                .ids
                .find_entry(hash, |candidate| *candidate == id)
                .expect("transaction addition is interned");
            entry.remove();
            self.values.pop();
        }
        self.compatibility_values.take();
    }

    pub fn from_values(values: Vec<String>) -> Self {
        let mut interner = Self {
            values,
            ..Self::default()
        };
        interner.ids = build_ids(&interner.values, &interner.hasher, 0);
        interner
    }

    pub fn from_program(program: Arc<crate::Program>) -> Self {
        Self::from_shared_program(program, SharedPool::Strings)
    }

    pub fn from_program_variables(program: Arc<crate::Program>) -> Self {
        let hasher = foldhash::fast::RandomState::default();
        let ids = build_ids(&program.variables, &hasher, 0);
        if ids.len() != program.variables.len() {
            let mut interner = Self::default();
            for value in &program.variables {
                interner.intern(value);
            }
            return interner;
        }
        Self {
            base: Some(Arc::new(SharedBase {
                program,
                pool: SharedPool::Variables,
                ids,
            })),
            hasher,
            ..Self::default()
        }
    }

    fn from_shared_program(program: Arc<crate::Program>, pool: SharedPool) -> Self {
        let hasher = foldhash::fast::RandomState::default();
        let values = match pool {
            SharedPool::Strings => &program.strings,
            SharedPool::Variables => &program.variables,
        };
        let ids = build_ids(values, &hasher, 0);
        Self {
            base: Some(Arc::new(SharedBase { program, pool, ids })),
            hasher,
            ..Self::default()
        }
    }

    fn local_id_with_hash(&self, value: &str, hash: u64) -> Option<u32> {
        self.local_id_ref_with_hash(value, hash).copied()
    }

    fn local_id_ref_with_hash(&self, value: &str, hash: u64) -> Option<&u32> {
        self.ids.find(hash, |id| {
            self.values
                .get(self.base_len_index(*id))
                .is_some_and(|stored| stored == value)
        })
    }

    fn base_id_with_hash(&self, value: &str, hash: u64) -> Option<u32> {
        self.base_id_ref_with_hash(value, hash).copied()
    }

    fn base_id_ref_with_hash(&self, value: &str, hash: u64) -> Option<&u32> {
        let base = self.base.as_ref()?;
        base.ids.find(hash, |id| {
            base.values()
                .get(*id as usize)
                .is_some_and(|stored| stored == value)
        })
    }

    fn base_len(&self) -> usize {
        self.base.as_ref().map_or(0, |base| base.values().len())
    }

    fn base_len_index(&self, id: u32) -> usize {
        (id as usize).saturating_sub(self.base_len())
    }

    pub fn intern(&mut self, value: impl AsRef<str>) -> u32 {
        let value = value.as_ref();
        let hash = self.hasher.hash_one(value);
        if let Some(id) = self
            .local_id_with_hash(value, hash)
            .or_else(|| self.base_id_with_hash(value, hash))
        {
            return id;
        }
        let id = self.len() as u32;
        self.values.push(value.to_owned());
        let base_len = self.base_len();
        let values = &self.values;
        let hasher = self.hasher.clone();
        self.ids.insert_unique(hash, id, move |stored_id| {
            hasher.hash_one(&values[*stored_id as usize - base_len])
        });
        self.compatibility_values.take();
        id
    }

    pub fn intern_upper(&mut self, value: impl AsRef<str>) -> u32 {
        let value = value.as_ref().trim();
        self.id(value)
            .unwrap_or_else(|| self.intern(value.to_uppercase()))
    }

    pub fn get(&self, id: u32) -> Option<&str> {
        if let Some(base) = &self.base {
            if let Some(value) = base.values().get(id as usize) {
                return Some(value);
            }
            return self
                .values
                .get(id as usize - base.values().len())
                .map(String::as_str);
        }
        self.values.get(id as usize).map(String::as_str)
    }

    /// Materializes shared strings; prefer `len` or `iter_values` when no slice is needed.
    pub fn values(&self) -> &[String] {
        let Some(base) = &self.base else {
            return &self.values;
        };
        self.compatibility_values.get_or_init(|| {
            let mut values = Vec::with_capacity(self.len());
            values.extend(base.values().iter().cloned());
            values.extend(self.values.iter().cloned());
            values
        })
    }

    pub fn iter_values(&self) -> impl Iterator<Item = &String> {
        self.base
            .iter()
            .flat_map(|base| base.values().iter())
            .chain(self.values.iter())
    }

    pub fn len(&self) -> usize {
        self.base_len() + self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn id(&self, value: &str) -> Option<u32> {
        self.id_ref(value).copied()
    }

    pub fn id_ref(&self, value: &str) -> Option<&u32> {
        let hash = self.hasher.hash_one(value);
        self.local_id_ref_with_hash(value, hash)
            .or_else(|| self.base_id_ref_with_hash(value, hash))
    }

    pub fn into_values(self) -> Vec<String> {
        if let Some(values) = self.compatibility_values.into_inner() {
            return values;
        }
        let Some(base) = self.base else {
            return self.values;
        };
        let mut values = Vec::with_capacity(base.values().len() + self.values.len());
        values.extend(base.values().iter().cloned());
        values.extend(self.values);
        values
    }

    pub fn into_additions(self) -> Vec<String> {
        self.values
    }
}

fn build_ids(
    values: &[String],
    hasher: &foldhash::fast::RandomState,
    offset: usize,
) -> HashTable<u32> {
    let mut ids = HashTable::with_capacity(values.len());
    for index in 0..values.len() {
        let value = &values[index];
        let hash = hasher.hash_one(value);
        if ids
            .find(hash, |stored_id| {
                values
                    .get(*stored_id as usize - offset)
                    .is_some_and(|stored| stored == value)
            })
            .is_some()
        {
            continue;
        }
        let hasher = hasher.clone();
        ids.insert_unique(hash, (offset + index) as u32, move |stored_id| {
            hasher.hash_one(&values[*stored_id as usize - offset])
        });
    }
    ids
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::Interner;

    #[test]
    fn preserves_duplicate_ids_and_values() {
        let mut interner = Interner::default();
        let first = interner.intern("VALUE");
        let duplicate = interner.intern(String::from("VALUE"));
        assert_eq!(first, 0);
        assert_eq!(duplicate, first);
        assert_eq!(interner.values(), &[String::from("VALUE")]);
        assert_eq!(interner.id("VALUE"), Some(first));
    }

    #[test]
    fn preserves_unicode_values_across_table_resizes() {
        let mut interner = Interner::default();
        for index in 0..4096 {
            interner.intern(format!("名前_{index}_測定"));
        }
        for index in 0..4096 {
            let value = format!("名前_{index}_測定");
            assert_eq!(interner.id(&value), Some(index));
            assert_eq!(interner.intern(&value), index);
        }
        assert_eq!(interner.get(2048), Some("名前_2048_測定"));
    }

    #[test]
    fn clone_keeps_ids_and_lookup_independent() {
        let mut original = Interner::default();
        original.intern("RESULT");
        original.intern_upper("  結果 ");
        let mut clone = original.clone();
        assert_eq!(clone.id("RESULT"), Some(0));
        assert_eq!(clone.id("結果"), Some(1));
        clone.intern("CLONE_ONLY");
        assert_eq!(original.id("CLONE_ONLY"), None);
        assert_eq!(clone.id("CLONE_ONLY"), Some(2));
    }

    #[test]
    fn from_values_preserves_duplicate_slots_and_appends_after_all_slots() {
        let mut interner =
            Interner::from_values(vec!["first".into(), "first".into(), "second".into()]);
        assert_eq!(interner.values(), ["first", "first", "second"]);
        assert_eq!(interner.id("first"), Some(0));
        assert_eq!(interner.id("second"), Some(2));
        assert_eq!(interner.intern("first"), 0);
        assert_eq!(interner.intern("third"), 3);
        assert_eq!(interner.values(), ["first", "first", "second", "third"]);
    }

    #[test]
    fn shared_program_base_preserves_ids_and_shares_storage() {
        let program = crate::Program {
            strings: vec!["first".into(), "first".into(), "second".into()],
            ..crate::Program::default()
        };
        let program = Arc::new(program);
        let interner = Interner::from_program(Arc::clone(&program));
        assert_eq!(interner.len(), 3);
        assert_eq!(interner.id("first"), Some(0));
        assert_eq!(interner.id("second"), Some(2));
        assert_eq!(interner.get(1), Some("first"));
        assert_eq!(
            interner.get(2).unwrap().as_ptr(),
            program.strings[2].as_ptr()
        );
        assert_eq!(interner.iter_values().count(), 3);
    }

    #[test]
    fn shared_clone_keeps_base_independent_from_local_additions() {
        let program = crate::Program {
            strings: vec!["base".into()],
            ..crate::Program::default()
        };
        let mut original = Interner::from_program(Arc::new(program));
        original.intern("local");
        let mut clone = original.clone();
        assert_eq!(clone.id("base"), Some(0));
        assert_eq!(clone.id("local"), Some(1));
        clone.intern("clone-only");
        assert_eq!(original.id("clone-only"), None);
        assert_eq!(original.len(), 2);
        assert_eq!(clone.len(), 3);
    }

    #[test]
    fn shared_ids_survive_local_table_growth_without_copying_base() {
        let program = Arc::new(crate::Program {
            strings: vec!["base".into(), "base".into()],
            ..crate::Program::default()
        });
        let mut interner = Interner::from_program(program.clone());
        for index in 0..4096 {
            assert_eq!(interner.intern(format!("追加_{index}")), index + 2);
        }
        let _ = interner.values();
        let clone = interner.clone();
        assert!(clone.compatibility_values.get().is_none());
        for index in 0..4096 {
            assert_eq!(clone.id(&format!("追加_{index}")), Some(index + 2));
        }
        assert_eq!(clone.id("base"), Some(0));
        assert_eq!(clone.get(1), Some("base"));
        assert!(clone.get(u32::MAX).is_none());
        assert_eq!(clone.get(0).unwrap().as_ptr(), program.strings[0].as_ptr());
    }

    #[test]
    fn shared_values_materialization_is_invalidated_by_intern() {
        let program = crate::Program {
            strings: vec!["base".into()],
            ..crate::Program::default()
        };
        let mut interner = Interner::from_program(Arc::new(program));
        assert_eq!(interner.values(), ["base"]);
        interner.intern("added");
        assert_eq!(interner.values(), ["base", "added"]);
        assert_eq!(interner.into_values(), ["base", "added"]);
    }

    #[test]
    fn extracting_additions_releases_the_shared_program() {
        let program = Arc::new(crate::Program {
            strings: vec!["base".into()],
            ..crate::Program::default()
        });
        let mut interner = Interner::from_program(program.clone());
        interner.intern("added");
        let _ = interner.values();
        let additions = interner.into_additions();
        assert_eq!(additions, ["added"]);
        assert_eq!(Arc::strong_count(&program), 1);
    }

    #[test]
    fn shared_program_variable_base_preserves_ids_and_shares_storage() {
        let program = Arc::new(crate::Program {
            variables: vec!["FIRST".into(), "SECOND".into()],
            ..crate::Program::default()
        });
        let mut interner = Interner::from_program_variables(program.clone());
        assert_eq!(interner.len(), 2);
        assert_eq!(interner.id("FIRST"), Some(0));
        assert_eq!(interner.get(1), Some("SECOND"));
        assert_eq!(
            interner.get(1).unwrap().as_ptr(),
            program.variables[1].as_ptr()
        );
        assert_eq!(interner.intern("THIRD"), 2);
    }

    #[test]
    fn duplicate_program_variables_fall_back_to_deduplicated_slots() {
        let program = Arc::new(crate::Program {
            variables: vec!["FIRST".into(), "FIRST".into(), "SECOND".into()],
            ..crate::Program::default()
        });
        let interner = Interner::from_program_variables(program);
        assert_eq!(interner.values(), ["FIRST", "SECOND"]);
        assert_eq!(interner.id("FIRST"), Some(0));
        assert_eq!(interner.id("SECOND"), Some(1));
    }

    #[test]
    fn transaction_rolls_back_additions_and_keeps_ids_stable() {
        let program = Arc::new(crate::Program {
            strings: vec!["base".into(), "base".into()],
            ..crate::Program::default()
        });
        let mut interner = Interner::from_program(program);
        let kept = interner.intern("kept");
        {
            let mut tx = interner.transaction();
            assert_eq!(tx.intern("kept"), kept);
            assert_eq!(tx.intern("discarded"), 3);
            assert_eq!(tx.values(), ["base", "base", "kept", "discarded"]);
        }
        assert_eq!(interner.values(), ["base", "base", "kept"]);
        assert_eq!(interner.id("discarded"), None);
        {
            let mut tx = interner.transaction();
            assert_eq!(tx.intern("replacement"), 3);
            tx.commit();
        }
        assert_eq!(interner.id("replacement"), Some(3));
        assert_eq!(interner.id("kept"), Some(kept));
    }
}
