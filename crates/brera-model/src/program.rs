use serde::{Deserialize, Serialize, de::SeqAccess, ser::SerializeSeq};
use std::{
    collections::BTreeMap,
    ops::{Index, IndexMut, Range},
    sync::Arc,
};

use crate::{ExprCode, compatibility_generated::CompatibilityProfile};

pub type SourceId = u32;
pub type FunctionId = u32;
pub type VariableId = u32;
// Reserved dispatch-list separator; it is never a function id.
pub const DISPATCH_STAGE: FunctionId = u32::MAX;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileApproximation {
    pub builtin: String,
    pub reason: String,
    pub span: Span,
    pub count: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFunction {
    pub name: String,
    #[serde(default)]
    pub source_name: String,
    pub span: Span,
    pub diagnostics: Vec<crate::Diagnostic>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileStats {
    pub source_count: u32,
    pub source_bytes: u64,
    pub function_count: u32,
    pub callable_functions: u32,
    pub skipped_functions: u32,
    pub instruction_count: u32,
}

pub(crate) const INSTRUCTION_CHUNK_SIZE: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstructionStore {
    chunks: Vec<Vec<Instruction>>,
    len: usize,
}

pub struct InstructionIter<'a> {
    chunks: std::slice::Iter<'a, Vec<Instruction>>,
    current: Option<std::slice::Iter<'a, Instruction>>,
}

pub struct InstructionIterMut<'a> {
    chunks: std::slice::IterMut<'a, Vec<Instruction>>,
    current: Option<std::slice::IterMut<'a, Instruction>>,
}

impl<'a> Iterator for InstructionIter<'a> {
    type Item = &'a Instruction;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &mut self.current
                && let Some(instruction) = current.next()
            {
                return Some(instruction);
            }
            self.current = self.chunks.next().map(|chunk| chunk.iter());
            self.current.as_ref()?;
        }
    }
}

impl<'a> Iterator for InstructionIterMut<'a> {
    type Item = &'a mut Instruction;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &mut self.current
                && let Some(instruction) = current.next()
            {
                return Some(instruction);
            }
            self.current = self.chunks.next().map(|chunk| chunk.iter_mut());
            self.current.as_ref()?;
        }
    }
}

impl InstructionStore {
    pub(crate) fn from_chunks(chunks: Vec<Vec<Instruction>>) -> Self {
        assert!(chunks.iter().enumerate().all(|(index, chunk)| {
            !chunk.is_empty()
                && (index + 1 == chunks.len() || chunk.len() == INSTRUCTION_CHUNK_SIZE)
                && chunk.len() <= INSTRUCTION_CHUNK_SIZE
        }));
        let len = chunks.iter().map(Vec::len).sum();
        Self { chunks, len }
    }

    pub fn push(&mut self, instruction: Instruction) {
        if self
            .chunks
            .last()
            .is_none_or(|chunk| chunk.len() == INSTRUCTION_CHUNK_SIZE)
        {
            self.chunks.push(Vec::with_capacity(INSTRUCTION_CHUNK_SIZE));
        }
        self.chunks
            .last_mut()
            .expect("instruction chunk")
            .push(instruction);
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, index: usize) -> Option<&Instruction> {
        self.chunks
            .get(index / INSTRUCTION_CHUNK_SIZE)
            .and_then(|chunk| chunk.get(index % INSTRUCTION_CHUNK_SIZE))
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Instruction> {
        self.chunks
            .get_mut(index / INSTRUCTION_CHUNK_SIZE)
            .and_then(|chunk| chunk.get_mut(index % INSTRUCTION_CHUNK_SIZE))
    }

    pub fn iter(&self) -> InstructionIter<'_> {
        InstructionIter {
            chunks: self.chunks.iter(),
            current: None,
        }
    }

    pub fn iter_mut(&mut self) -> InstructionIterMut<'_> {
        InstructionIterMut {
            chunks: self.chunks.iter_mut(),
            current: None,
        }
    }

    pub fn iter_range(&self, range: Range<usize>) -> impl Iterator<Item = &Instruction> {
        let (first_chunk, last_chunk) = range_chunks(&range, self.len);
        self.chunks
            .iter()
            .enumerate()
            .skip(first_chunk)
            .take(last_chunk.saturating_sub(first_chunk))
            .flat_map(move |(chunk_index, chunk)| {
                let bounds =
                    chunk_bounds(&range, chunk_index, first_chunk, last_chunk, chunk.len());
                chunk[bounds].iter()
            })
    }

    pub fn iter_range_mut(
        &mut self,
        range: Range<usize>,
    ) -> impl Iterator<Item = &mut Instruction> {
        let (first_chunk, last_chunk) = range_chunks(&range, self.len);
        self.chunks
            .iter_mut()
            .enumerate()
            .skip(first_chunk)
            .take(last_chunk.saturating_sub(first_chunk))
            .flat_map(move |(chunk_index, chunk)| {
                let bounds =
                    chunk_bounds(&range, chunk_index, first_chunk, last_chunk, chunk.len());
                chunk[bounds].iter_mut()
            })
    }
}

fn range_chunks(range: &Range<usize>, len: usize) -> (usize, usize) {
    assert!(range.start <= range.end && range.end <= len);
    (
        range.start / INSTRUCTION_CHUNK_SIZE,
        range.end.div_ceil(INSTRUCTION_CHUNK_SIZE),
    )
}

fn chunk_bounds(
    range: &Range<usize>,
    chunk_index: usize,
    first_chunk: usize,
    last_chunk: usize,
    chunk_len: usize,
) -> Range<usize> {
    let start = if chunk_index == first_chunk {
        range.start % INSTRUCTION_CHUNK_SIZE
    } else {
        0
    };
    let end = if chunk_index + 1 == last_chunk {
        let remainder = range.end % INSTRUCTION_CHUNK_SIZE;
        if remainder == 0 { chunk_len } else { remainder }
    } else {
        chunk_len
    };
    start..end
}

impl<'a> IntoIterator for &'a InstructionStore {
    type Item = &'a Instruction;
    type IntoIter = InstructionIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut InstructionStore {
    type Item = &'a mut Instruction;
    type IntoIter = InstructionIterMut<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl Index<usize> for InstructionStore {
    type Output = Instruction;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("instruction index out of bounds")
    }
}

impl IndexMut<usize> for InstructionStore {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        let chunk = self
            .chunks
            .get_mut(index / INSTRUCTION_CHUNK_SIZE)
            .expect("instruction index out of bounds");
        chunk
            .get_mut(index % INSTRUCTION_CHUNK_SIZE)
            .expect("instruction index out of bounds")
    }
}

impl Serialize for InstructionStore {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut sequence = serializer.serialize_seq(Some(self.len))?;
        for instruction in self.iter() {
            sequence.serialize_element(instruction)?;
        }
        sequence.end()
    }
}

const CACHE_BLOCK_SIZE: usize = 4096;

struct CacheBlockRef<'a> {
    store: &'a InstructionStore,
    range: Range<usize>,
}

impl Serialize for CacheBlockRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.range.len()))?;
        for instruction in self.store.iter_range(self.range.clone()) {
            sequence.serialize_element(&CachedInstructionRef::from(instruction))?;
        }
        sequence.end()
    }
}

impl InstructionStore {
    pub fn cache_block(&self, index: usize) -> Option<impl Serialize + '_> {
        let start = index.checked_mul(CACHE_BLOCK_SIZE)?;
        (start < self.len).then(|| CacheBlockRef {
            store: self,
            range: start..self.len.min(start.saturating_add(CACHE_BLOCK_SIZE)),
        })
    }

    pub fn read_cache_block<'de, D: serde::Deserializer<'de>>(
        &mut self,
        decoder: D,
        total: usize,
    ) -> Result<(), D::Error> {
        struct Block(usize);

        impl<'de> serde::de::Visitor<'de> for Block {
            type Value = Vec<Instruction>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "a block of {} instructions", self.0)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                if seq.size_hint() != Some(self.0) {
                    return Err(serde::de::Error::custom(
                        "invalid cached instruction block size",
                    ));
                }
                let mut block = Vec::with_capacity(self.0);
                for i in 0..self.0 {
                    let item = seq
                        .next_element::<CachedInstruction>()?
                        .ok_or_else(|| serde::de::Error::invalid_length(i, &self))?;
                    block.push(Instruction::from(item));
                }
                Ok(block)
            }
        }

        let count = total.saturating_sub(self.len).min(CACHE_BLOCK_SIZE);
        if count == 0
            || !self.len.is_multiple_of(CACHE_BLOCK_SIZE)
            || total > crate::MAX_COMPILE_INSTRUCTIONS
        {
            return Err(serde::de::Error::custom("invalid cached instruction count"));
        }
        let block = decoder.deserialize_seq(Block(count))?;
        if CACHE_BLOCK_SIZE == INSTRUCTION_CHUNK_SIZE {
            self.chunks.push(block);
            self.len += count;
        } else {
            for instruction in block {
                self.push(instruction);
            }
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for InstructionStore {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct InstructionStoreVisitor;

        impl<'de> serde::de::Visitor<'de> for InstructionStoreVisitor {
            type Value = InstructionStore;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a sequence of bytecode instructions")
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                if sequence
                    .size_hint()
                    .is_some_and(|length| length > crate::MAX_COMPILE_INSTRUCTIONS)
                {
                    return Err(serde::de::Error::custom(
                        "instruction count exceeds the supported limit",
                    ));
                }
                let mut store = InstructionStore::default();
                while let Some(instruction) = sequence.next_element::<Instruction>()? {
                    if store.len == crate::MAX_COMPILE_INSTRUCTIONS {
                        return Err(serde::de::Error::custom(
                            "instruction count exceeds the supported limit",
                        ));
                    }
                    store.push(instruction);
                }
                Ok(store)
            }
        }

        deserializer.deserialize_seq(InstructionStoreVisitor)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableTarget {
    pub variable: VariableId,
    pub indices: Vec<ExprCode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum ReferenceSource {
    Variable(VariableId),
    Name(ExprCode),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ValueType {
    #[default]
    Integer,
    String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComputedVariable {
    #[default]
    None,
    Random,
    CharacterCount,
    LastLoadText,
    LastLoadVersion,
    LastLoadNo,
    LineCount,
    IsTimeout,
    IntMax,
    IntMin,
    RuntimeVersion,
    SourceFile,
    Function,
    SourceLine,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CharacterOperation {
    AddVoid,
    AddCopy,
    Copy,
    Delete,
    DeleteAll,
    Swap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StatusPrint {
    Ability,
    Talent,
    Mark,
    Experience,
    Parameter,
    Item,
    ShopItem,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixedExpression {
    pub value: ExprCode,
    pub pixels: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrintShape {
    Rectangle,
    Space,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableLayout {
    pub value_type: ValueType,
    pub dimensions: Vec<u32>,
    pub character: bool,
    pub constant: bool,
    pub global: bool,
    pub reference: bool,
    pub save_data: bool,
    pub dynamic: bool,
    pub computed: ComputedVariable,
    pub forbidden: bool,
    pub default_int: i64,
    pub initial_values: Vec<ExprCode>,
    pub initializer_span: Span,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EastAsianLanguage {
    #[default]
    Japanese,
    Korean,
    ChineseHans,
    ChineseHant,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    pub foreground_color: u32,
    pub background_color: u32,
    pub focus_color: u32,
    pub font_name: String,
    pub money_label: String,
    pub money_first: bool,
    pub load_label: String,
    pub draw_line_string: String,
    pub bar_char1: char,
    pub bar_char2: char,
    pub timeup_label: String,
    pub max_shop_item: i64,
    pub title_menu_string0: String,
    pub title_menu_string1: String,
    pub com_able_default: i64,
    pub exp_levels: Vec<i64>,
    pub palam_levels: Vec<i64>,
    pub pband_default: i64,
    pub relation_default: i64,
    pub stain_default: Vec<i64>,
    #[serde(default)]
    pub sp_characters: bool,
    #[serde(default)]
    pub varsize_erd: bool,
    #[serde(default)]
    pub east_asian_language: EastAsianLanguage,
    #[serde(default)]
    pub use_rename: bool,
    #[serde(default = "default_true")]
    pub use_replace: bool,
    #[serde(default = "default_true")]
    pub use_erd: bool,
    #[serde(default = "default_save_data_count")]
    pub save_data_count: i64,
    #[serde(default = "default_true")]
    pub auto_save: bool,
    #[serde(default)]
    pub use_save_folder: bool,
    #[serde(default)]
    pub system_save_in_binary: bool,
    #[serde(default)]
    pub system_save_in_utf8: bool,
    #[serde(default = "default_valid_extensions")]
    pub valid_extensions: Vec<String>,
    #[serde(default = "default_print_c_per_line")]
    pub print_c_per_line: i64,
    #[serde(default = "default_print_c_length")]
    pub print_c_length: i64,
    #[serde(default)]
    pub forbid_update_check: bool,
    #[serde(default)]
    pub allow_long_input_by_mouse: bool,
    #[serde(default)]
    pub use_lazy_loading: bool,
    #[serde(default)]
    pub runtime_values: BTreeMap<String, crate::ProjectConfigValue>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            foreground_color: 0xc0c0c0,
            background_color: 0,
            focus_color: 0xffff00,
            font_name: "ＭＳ ゴシック".into(),
            money_label: "$".into(),
            money_first: true,
            load_label: "Now Loading...".into(),
            draw_line_string: "-".into(),
            bar_char1: '*',
            bar_char2: '.',
            timeup_label: "時間切れ".into(),
            max_shop_item: 100,
            title_menu_string0: "最初からはじめる".into(),
            title_menu_string1: "ロードしてはじめる".into(),
            com_able_default: 1,
            exp_levels: vec![0, 1, 4, 20, 50, 200],
            palam_levels: vec![
                0, 100, 500, 3_000, 10_000, 30_000, 60_000, 100_000, 150_000, 250_000,
            ],
            pband_default: 4,
            relation_default: 0,
            stain_default: vec![0, 0, 2, 1, 8],
            sp_characters: false,
            varsize_erd: false,
            east_asian_language: EastAsianLanguage::Japanese,
            use_rename: false,
            use_replace: true,
            use_erd: true,
            save_data_count: default_save_data_count(),
            auto_save: true,
            use_save_folder: false,
            system_save_in_binary: false,
            system_save_in_utf8: false,
            valid_extensions: default_valid_extensions(),
            print_c_per_line: default_print_c_per_line(),
            print_c_length: default_print_c_length(),
            forbid_update_check: false,
            allow_long_input_by_mouse: false,
            use_lazy_loading: false,
            runtime_values: BTreeMap::new(),
        }
    }
}

impl ProjectConfig {
    pub fn variable_name_key(&self, name: &str) -> String {
        let name = name.trim();
        if self.runtime_flag("IgnoreCase") {
            crate::identifier::key(name)
        } else {
            name.to_owned()
        }
    }

    pub fn variable_name_key_preserving_whitespace(&self, name: &str) -> String {
        if self.runtime_flag("IgnoreCase") {
            crate::identifier::key_preserving_whitespace(name)
        } else {
            name.to_owned()
        }
    }

    pub fn function_names_ignore_case(&self) -> bool {
        self.runtime_flag("IgnoreCase") && !self.runtime_flag("CompatiFunctionNoignoreCase")
    }

    pub fn function_name_key(&self, name: &str) -> String {
        let name = name.trim();
        if self.function_names_ignore_case() {
            crate::identifier::key(name)
        } else {
            name.to_owned()
        }
    }

    pub fn function_name_key_preserving_whitespace(&self, name: &str) -> String {
        if self.function_names_ignore_case() {
            crate::identifier::key_preserving_whitespace(name)
        } else {
            name.to_owned()
        }
    }
}

const fn default_true() -> bool {
    true
}

fn default_valid_extensions() -> Vec<String> {
    vec!["txt".into()]
}

const fn default_print_c_per_line() -> i64 {
    3
}

const fn default_print_c_length() -> i64 {
    25
}

const fn default_save_data_count() -> i64 {
    20
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub source: SourceId,
    pub line: u32,
    pub column: u32,
    pub length: u32,
}

impl Span {
    pub const fn line(source: SourceId, line: u32, length: usize) -> Self {
        Self {
            source,
            line,
            column: 1,
            length: length as u32,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramSource {
    pub path: String,
    pub text: String,
    #[serde(default)]
    pub layer: i32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramBundle {
    #[serde(default)]
    pub translations: crate::TranslationTables,
    #[serde(default)]
    pub profile: CompatibilityProfile,
    #[serde(default)]
    pub debug_mode: bool,
    #[serde(default)]
    pub gamebase_version_defined: bool,
    pub sources: Vec<ProgramSource>,
    #[serde(default)]
    pub initial_variables: Vec<BundleVariable>,
    #[serde(default)]
    pub renames: Vec<SourceRename>,
    #[serde(default)]
    pub project_config: Option<ProjectConfig>,
    #[serde(default)]
    pub character_templates: Vec<CharacterTemplate>,
    #[serde(default)]
    pub index_names: Vec<IndexName>,
    #[serde(default)]
    pub extended_data: ExtendedDataConfig,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtendedDataConfig {
    #[serde(default)]
    pub save_maps: Vec<String>,
    #[serde(default)]
    pub global_maps: Vec<String>,
    #[serde(default)]
    pub static_maps: Vec<String>,
    #[serde(default)]
    pub save_xmls: Vec<String>,
    #[serde(default)]
    pub global_xmls: Vec<String>,
    #[serde(default)]
    pub static_xmls: Vec<String>,
    #[serde(default)]
    pub save_data_tables: Vec<String>,
    #[serde(default)]
    pub global_data_tables: Vec<String>,
    #[serde(default)]
    pub static_data_tables: Vec<String>,
}

impl ExtendedDataConfig {
    pub fn merge(&mut self, other: Self) {
        merge_unique(&mut self.save_maps, other.save_maps);
        merge_unique(&mut self.global_maps, other.global_maps);
        merge_unique(&mut self.static_maps, other.static_maps);
        merge_unique(&mut self.save_xmls, other.save_xmls);
        merge_unique(&mut self.global_xmls, other.global_xmls);
        merge_unique(&mut self.static_xmls, other.static_xmls);
        merge_unique(&mut self.save_data_tables, other.save_data_tables);
        merge_unique(&mut self.global_data_tables, other.global_data_tables);
        merge_unique(&mut self.static_data_tables, other.static_data_tables);
    }
}

fn merge_unique(target: &mut Vec<String>, values: Vec<String>) {
    for value in values {
        if !target.contains(&value) {
            target.push(value);
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRename {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleVariable {
    pub name: String,
    #[serde(default)]
    pub indices: Vec<i64>,
    #[serde(default)]
    pub value: Option<InitialValue>,
    #[serde(default)]
    pub dimensions: Option<Vec<u32>>,
    #[serde(default)]
    pub forbidden: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectIntegerCase {
    pub value: i64,
    pub target: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectStringCase {
    pub value: u32,
    pub target: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectDispatchInstruction {
    pub variable: VariableId,
    pub integers: Vec<SelectIntegerCase>,
    pub strings: Vec<SelectStringCase>,
    pub fallback: u32,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum InitialValue {
    Int(i64),
    String(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterTemplate {
    pub no: i64,
    pub csv_no: i64,
    #[serde(default)]
    pub special: bool,
    pub values: Vec<BundleVariable>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexName {
    pub variable: String,
    pub dimension: u32,
    pub name: String,
    pub index: i64,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedInitialVariable {
    pub variable: VariableId,
    pub indices: Vec<i64>,
    pub value: InitialValue,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedCharacterTemplate {
    pub no: i64,
    pub csv_no: i64,
    pub special: bool,
    pub values: Vec<LinkedInitialVariable>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SystemPhase {
    Title,
    First,
    Shop,
    Train,
    AfterTrain,
    TurnEnd,
    Ablup,
}

macro_rules! boxed_instruction {
    ($name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $(pub $field: $ty),* }
    };
}

boxed_instruction!(DataTableColumnOptionsInstruction { table: ExprCode, column: ExprCode, defaults: Vec<ExprCode>, span: Span });
boxed_instruction!(VarSetInstruction { target: VariableTarget, value: Option<ExprCode>, start: Option<ExprCode>, end: Option<ExprCode>, span: Span });
boxed_instruction!(CharacterVarSetInstruction { variable: VariableId, index: ExprCode, value: Option<ExprCode>, start: Option<ExprCode>, end: Option<ExprCode>, span: Span });
boxed_instruction!(SplitInstruction {
    value: ExprCode,
    separator: ExprCode,
    target: VariableTarget,
    count: VariableTarget,
    span: Span
});
boxed_instruction!(ArrayShiftInstruction { target: VariableTarget, shift: ExprCode, fill: ExprCode, start: Option<ExprCode>, count: Option<ExprCode>, span: Span });
boxed_instruction!(FaultInstruction { code: String, message: String, checks: Vec<(ExprCode, ValueType)>, span: Span });
boxed_instruction!(JumpIfLoopEndInstruction {
    variable: VariableTarget,
    end: VariableTarget,
    step: VariableTarget,
    target: u32,
    span: Span
});
boxed_instruction!(SaveCharaInstruction { name: ExprCode, description: ExprCode, characters: Vec<ExprCode>, span: Span });
boxed_instruction!(ArrayRemoveInstruction {
    target: VariableTarget,
    start: ExprCode,
    count: ExprCode,
    span: Span
});
boxed_instruction!(ArraySortInstruction { target: VariableTarget, descending: bool, start: Option<ExprCode>, count: Option<ExprCode>, span: Span });
boxed_instruction!(TimesInstruction {
    target: VariableTarget,
    numerator: ExprCode,
    denominator: i64,
    static_factor: Option<u64>,
    span: Span
});
boxed_instruction!(SwapInstruction {
    left: VariableTarget,
    right: VariableTarget,
    span: Span
});
boxed_instruction!(PrintDataInstruction { target: Option<VariableTarget>, choices: Vec<Vec<ExprCode>>, newline: bool, wait: bool, kana: bool, default_color: bool, span: Span });
boxed_instruction!(StringDataInstruction { target: VariableTarget, choices: Vec<Vec<ExprCode>>, span: Span });
boxed_instruction!(SetInstruction {
    target: VariableTarget,
    value: ExprCode,
    span: Span
});
boxed_instruction!(SetManyInstruction { target: VariableTarget, values: Vec<ExprCode>, span: Span });
boxed_instruction!(AddInstruction {
    target: VariableTarget,
    value: ExprCode,
    span: Span
});
boxed_instruction!(UpdateInstruction {
    target: VariableTarget,
    value: ExprCode,
    operation: crate::BinaryOp,
    span: Span
});
boxed_instruction!(BitUpdateInstruction { target: VariableTarget, bits: Vec<ExprCode>, operation: BitOperation, span: Span });
boxed_instruction!(HtmlTagSplitInstruction {
    value: ExprCode,
    output: VariableId,
    count: VariableTarget,
    span: Span
});
boxed_instruction!(DynamicCallInstruction { name: ExprCode, arguments: Vec<Option<ExprCode>>, tail: bool, optional: bool, expression_only: bool, missing_target: Option<u32>, span: Span });
boxed_instruction!(GraphicsInstruction { command: GraphicsCommand, arguments: Vec<ExprCode>, matrix: Option<VariableTarget>, span: Span });
boxed_instruction!(PrintButtonInstruction { label: ExprCode, value: ExprCode, column: Option<bool>, span: Span });
boxed_instruction!(HtmlPrintInstruction { value: ExprCode, to_buffer: Option<ExprCode>, span: Span });
boxed_instruction!(PrintImageInstruction { values: Vec<ExprCode>, pixels: Vec<bool>, span: Span });
boxed_instruction!(SaveDataInstruction {
    slot: ExprCode,
    description: ExprCode,
    span: Span
});
boxed_instruction!(ArrayCopyInstruction {
    source: ExprCode,
    destination: ExprCode,
    span: Span
});
boxed_instruction!(TimedWaitInstruction {
    timeout: ExprCode,
    force: ExprCode,
    span: Span
});
boxed_instruction!(PickupCharactersInstruction { values: Vec<ExprCode>, allow_negative: Vec<bool>, span: Span });
boxed_instruction!(AudioInstruction { command: AudioCommand, path: Option<ExprCode>, value: Option<ExprCode>, span: Span });

macro_rules! instruction_types {
    ($( $name:ident { $( $(#[$attr:meta])* $field:ident : $ty:ty, )* }, )* ; $( $tuple:ident ($item:ty), )*) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "op", rename_all = "camelCase")]
        pub enum Instruction {
            $( $name { $( $(#[$attr])* $field: $ty, )* }, )*
            $( $tuple($item), )*
        }
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        enum CachedInstructionRef<'a> {
            $( $name { $( $field: &'a $ty, )* }, )*
            $( $tuple(&'a $item), )*
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum CachedInstruction {
            $( $name { $( $(#[$attr])* $field: $ty, )* }, )*
            $( $tuple($item), )*
        }
        impl<'a> From<&'a Instruction> for CachedInstructionRef<'a> {
            fn from(value: &'a Instruction) -> Self {
                match value {
                    $( Instruction::$name { $( $field, )* } => Self::$name { $( $field, )* }, )*
                    $( Instruction::$tuple(value) => Self::$tuple(value), )*
                }
            }
        }
        impl From<CachedInstruction> for Instruction {
            fn from(value: CachedInstruction) -> Self {
                match value {
                    $( CachedInstruction::$name { $( $field, )* } => Self::$name { $( $field, )* }, )*
                    $( CachedInstruction::$tuple(value) => Self::$tuple(value), )*
                }
            }
        }
    };
}

instruction_types! {
    TrackBuiltin {
        builtin: u32,
        span: Span,
    },
    Print {
        value: ExprCode,
        value_type: Option<ValueType>,
        plain: bool,
        newline: bool,
        column: Option<bool>,
        kana: bool,
        default_color: bool,
        span: Span,
    },
    DebugPrint {
        value: ExprCode,
        newline: bool,
        span: Span,
    },
    DebugClear {
        span: Span,
    },
    PrintValues {
        values: Vec<ExprCode>,
        newline: bool,
        kana: bool,
        default_color: bool,
        span: Span,
    },
    PrintSingle {
        values: Vec<ExprCode>,
        value_type: Option<ValueType>,
        kana: bool,
        default_color: bool,
        span: Span,
    },
    HtmlPrintIsland {
        value: ExprCode,
        span: Span,
    },
    HtmlPrintIslandClear {
        span: Span,
    },
    PrintShape {
        kind: PrintShape,
        values: Vec<MixedExpression>,
        span: Span,
    },
    PrintStatus {
        kind: StatusPrint,
        character: Option<Box<ExprCode>>,
        span: Span,
    },
    BreakButton {
        span: Span,
    },
    ReuseLine {
        value: ExprCode,
        span: Span,
    },
    SetFont {
        value: Option<Box<ExprCode>>,
        span: Span,
    },
    Alignment {
        value: String,
        span: Span,
    },
    FontStyle {
        value: ExprCode,
        add: bool,
        span: Span,
    },
    ForceKana {
        mode: ExprCode,
        span: Span,
    },
    SetInternal {
        variable: VariableId,
        value: ExprCode,
        span: Span,
    },
    ValidateCase {
        variable: VariableId,
        values: Vec<ExprCode>,
        span: Span,
    },
    DeclareDynamic {
        variable: VariableId,
        value: Option<Box<ExprCode>>,
        span: Span,
    },
    InitializeLocal {
        variable: VariableId,
        values: Vec<ExprCode>,
        span: Span,
    },
    VariableSize {
        variable: VariableId,
        span: Span,
    },
    DeleteData {
        slot: ExprCode,
        span: Span,
    },
    LoadData {
        slot: ExprCode,
        span: Span,
    },
    LoadGlobal {
        span: Span,
    },
    SaveGlobal {
        span: Span,
    },
    GetTime {
        span: Span,
    },
    LoadChara {
        name: ExprCode,
        span: Span,
    },
    BindReference {
        target: VariableId,
        source: Box<ReferenceSource>,
        span: Span,
    },
    StringLength {
        value: ExprCode,
        unicode: bool,
        span: Span,
    },
    EncodeUnicode {
        value: ExprCode,
        span: Span,
    },
    Randomize {
        seed: ExprCode,
        span: Span,
    },
    DumpRandom {
        target: VariableId,
        span: Span,
    },
    InitRandom {
        target: VariableId,
        span: Span,
    },
    Jump {
        target: u32,
        span: Span,
    },
    DynamicGoto {
        name: Box<ExprCode>,
        optional: bool,
        missing_target: Option<u32>,
        span: Span,
    },
    JumpIfFalse {
        condition: ExprCode,
        target: u32,
        span: Span,
    },
    Call {
        function: FunctionId,
        arguments: Arc<[Option<ExprCode>]>,
        tail: bool,
        span: Span,
    },
    DefaultTitle {
        #[serde(default)]
        force: bool,
        span: Span,
    },
    Begin {
        function: FunctionId,
        phase: SystemPhase,
        #[serde(default)]
        force: bool,
        span: Span,
    },
    CallEvent {
        function: FunctionId,
        span: Span,
    },
    Return {
        values: Arc<[ExprCode]>,
        function_value: bool,
        span: Span,
    },
    ReturnForm {
        value: ExprCode,
        span: Span,
    },
    Input {
        string: bool,
        one: bool,
        buttons_only: bool,
        arguments: Vec<ExprCode>,
        span: Span,
    },
    InputAny {
        span: Span,
    },
    TimedInput {
        string: bool,
        one: bool,
        arguments: Vec<ExprCode>,
        span: Span,
    },
    PrimitiveInput {
        timeout: ExprCode,
        span: Span,
    },
    Wait {
        any_key: bool,
        force: bool,
        span: Span,
    },
    ClearLine {
        lines: ExprCode,
        span: Span,
    },
    Redraw {
        mode: ExprCode,
        span: Span,
    },
    SetColor {
        components: Vec<ExprCode>,
        background: bool,
        span: Span,
    },
    SetNamedColor {
        rgb: u32,
        background: bool,
        span: Span,
    },
    ResetColor {
        background: bool,
        span: Span,
    },
    ResetGlobal {
        span: Span,
    },
    ResetData {
        span: Span,
    },
    ResetStain {
        character: ExprCode,
        span: Span,
    },
    DrawLine {
        value: Option<Box<ExprCode>>,
        approximation: bool,
        span: Span,
    },
    AddCharacters {
        values: Vec<ExprCode>,
        default: bool,
        special: bool,
        span: Span,
    },
    CharacterOperation {
        operation: CharacterOperation,
        values: Vec<ExprCode>,
        span: Span,
    },
    SortCharacters {
        key: Box<VariableTarget>,
        descending: bool,
        span: Span,
    },
    ParameterUpdate {
        character: Option<Box<ExprCode>>,
        span: Span,
    },
    Throw {
        value: ExprCode,
        span: Span,
    },
    Assert {
        condition: ExprCode,
        span: Span,
    },
    Restart {
        span: Span,
    },
    SkipDisplay {
        value: ExprCode,
        span: Span,
    },
    MessageSkip {
        value: ExprCode,
        span: Span,
    },
    NoSkip {
        enter: bool,
        span: Span,
    },
    Await {
        timeout: Option<Box<ExprCode>>,
        span: Span,
    },
    UpdateCheck {
        span: Span,
    },
    Quit {
        restart: bool,
        confirm: bool,
        span: Span,
    },
    SaveGame {
        save: bool,
        span: Span,
    },
    CallTrain {
        count: ExprCode,
        span: Span,
    },
    StopCallTrain {
        span: Span,
    },
    DoTrain {
        command: ExprCode,
        span: Span,
    },
    TextBox {
        command: TextBoxCommand,
        span: Span,
    },
    BackgroundImage {
        command: BackgroundImageCommand,
        arguments: Vec<ExprCode>,
        span: Span,
    },
    Tooltip {
        command: TooltipCommand,
        arguments: Vec<ExprCode>,
        span: Span,
    },
    Yield {
        span: Span,
    },
    Halt {
        span: Span,
    },
    ;
    PrintData(Box<PrintDataInstruction>),
    StringData(Box<StringDataInstruction>),
    PrintButton(Box<PrintButtonInstruction>),
    HtmlPrint(Box<HtmlPrintInstruction>),
    PrintImage(Box<PrintImageInstruction>),
    Set(Arc<SetInstruction>),
    SelectDispatch(Box<SelectDispatchInstruction>),
    SetMany(Box<SetManyInstruction>),
    DataTableColumnOptions(Box<DataTableColumnOptionsInstruction>),
    Add(Box<AddInstruction>),
    Update(Box<UpdateInstruction>),
    Times(Box<TimesInstruction>),
    VarSet(Box<VarSetInstruction>),
    CharacterVarSet(Box<CharacterVarSetInstruction>),
    SaveData(Box<SaveDataInstruction>),
    SaveChara(Box<SaveCharaInstruction>),
    BitUpdate(Box<BitUpdateInstruction>),
    Split(Box<SplitInstruction>),
    HtmlTagSplit(Box<HtmlTagSplitInstruction>),
    Swap(Box<SwapInstruction>),
    ArrayCopy(Box<ArrayCopyInstruction>),
    ArrayRemove(Box<ArrayRemoveInstruction>),
    ArraySort(Box<ArraySortInstruction>),
    ArrayShift(Box<ArrayShiftInstruction>),
    JumpIfLoopEnd(Arc<JumpIfLoopEndInstruction>),
    DynamicCall(Box<DynamicCallInstruction>),
    TimedWait(Box<TimedWaitInstruction>),
    PickupCharacters(Box<PickupCharactersInstruction>),
    Audio(Box<AudioInstruction>),
    Graphics(Box<GraphicsInstruction>),
    Fault(Box<FaultInstruction>),
}

impl Instruction {
    pub fn untracked(&self) -> &Self {
        self
    }

    pub fn untracked_mut(&mut self) -> &mut Self {
        self
    }

    pub fn span(&self) -> Span {
        match self {
            Self::TrackBuiltin { span, .. }
            | Self::Print { span, .. }
            | Self::DebugPrint { span, .. }
            | Self::DebugClear { span }
            | Self::PrintValues { span, .. }
            | Self::PrintSingle { span, .. }
            | Self::HtmlPrintIsland { span, .. }
            | Self::HtmlPrintIslandClear { span }
            | Self::PrintShape { span, .. }
            | Self::PrintStatus { span, .. }
            | Self::BreakButton { span }
            | Self::ReuseLine { span, .. }
            | Self::SetFont { span, .. }
            | Self::Alignment { span, .. }
            | Self::FontStyle { span, .. }
            | Self::ForceKana { span, .. }
            | Self::SetInternal { span, .. }
            | Self::ValidateCase { span, .. }
            | Self::DeclareDynamic { span, .. }
            | Self::InitializeLocal { span, .. }
            | Self::VariableSize { span, .. }
            | Self::DeleteData { span, .. }
            | Self::LoadData { span, .. }
            | Self::LoadGlobal { span }
            | Self::SaveGlobal { span }
            | Self::GetTime { span }
            | Self::LoadChara { span, .. }
            | Self::BindReference { span, .. }
            | Self::StringLength { span, .. }
            | Self::EncodeUnicode { span, .. }
            | Self::Randomize { span, .. }
            | Self::DumpRandom { span, .. }
            | Self::InitRandom { span, .. }
            | Self::Jump { span, .. }
            | Self::DynamicGoto { span, .. }
            | Self::JumpIfFalse { span, .. }
            | Self::Call { span, .. }
            | Self::DefaultTitle { span, .. }
            | Self::Begin { span, .. }
            | Self::CallEvent { span, .. }
            | Self::Return { span, .. }
            | Self::ReturnForm { span, .. }
            | Self::Input { span, .. }
            | Self::InputAny { span }
            | Self::TimedInput { span, .. }
            | Self::PrimitiveInput { span, .. }
            | Self::Wait { span, .. }
            | Self::ClearLine { span, .. }
            | Self::Redraw { span, .. }
            | Self::SetColor { span, .. }
            | Self::SetNamedColor { span, .. }
            | Self::ResetColor { span, .. }
            | Self::ResetGlobal { span }
            | Self::ResetData { span }
            | Self::ResetStain { span, .. }
            | Self::DrawLine { span, .. }
            | Self::AddCharacters { span, .. }
            | Self::CharacterOperation { span, .. }
            | Self::SortCharacters { span, .. }
            | Self::ParameterUpdate { span, .. }
            | Self::Throw { span, .. }
            | Self::Assert { span, .. }
            | Self::Restart { span }
            | Self::SkipDisplay { span, .. }
            | Self::MessageSkip { span, .. }
            | Self::NoSkip { span, .. }
            | Self::Await { span, .. }
            | Self::UpdateCheck { span }
            | Self::Quit { span, .. }
            | Self::SaveGame { span, .. }
            | Self::CallTrain { span, .. }
            | Self::StopCallTrain { span }
            | Self::DoTrain { span, .. }
            | Self::TextBox { span, .. }
            | Self::BackgroundImage { span, .. }
            | Self::Tooltip { span, .. }
            | Self::Yield { span }
            | Self::Halt { span } => *span,
            Self::DataTableColumnOptions(value) => value.span,
            Self::Times(value) => value.span,
            Self::Swap(value) => value.span,
            Self::PrintData(value) => value.span,
            Self::StringData(value) => value.span,
            Self::Set(value) => value.span,
            Self::SetMany(value) => value.span,
            Self::Add(value) => value.span,
            Self::Update(value) => value.span,
            Self::BitUpdate(value) => value.span,
            Self::HtmlTagSplit(value) => value.span,
            Self::DynamicCall(value) => value.span,
            Self::Graphics(value) => value.span,
            Self::PrintButton(value) => value.span,
            Self::HtmlPrint(value) => value.span,
            Self::PrintImage(value) => value.span,
            Self::SaveData(value) => value.span,
            Self::ArrayCopy(value) => value.span,
            Self::TimedWait(value) => value.span,
            Self::PickupCharacters(value) => value.span,
            Self::Audio(value) => value.span,
            Self::VarSet(value) => value.span,
            Self::CharacterVarSet(value) => value.span,
            Self::Split(value) => value.span,
            Self::ArrayShift(value) => value.span,
            Self::JumpIfLoopEnd(value) => value.span,
            Self::SaveChara(value) => value.span,
            Self::ArrayRemove(value) => value.span,
            Self::ArraySort(value) => value.span,
            Self::Fault(value) => value.span,
            Self::SelectDispatch(value) => value.span,
        }
    }
}

pub fn visit_instruction_function_calls(
    instruction: &Instruction,
    visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
) {
    fn expression(
        code: &ExprCode,
        visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
    ) {
        crate::visit_function_calls_with(code, visitor);
    }
    fn expressions(
        codes: &[ExprCode],
        visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
    ) {
        for code in codes {
            expression(code, visitor);
        }
    }
    fn optional(
        code: &Option<ExprCode>,
        visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
    ) {
        if let Some(code) = code {
            expression(code, visitor);
        }
    }
    fn target(
        target: &VariableTarget,
        visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
    ) {
        expressions(&target.indices, visitor);
    }
    fn optional_targets(
        target: &Option<Box<ExprCode>>,
        visitor: &mut impl FnMut(crate::FunctionCall<'_>) -> crate::DynamicMethodTraversal,
    ) {
        if let Some(target) = target {
            expression(target, visitor);
        }
    }

    match instruction {
        Instruction::Print { value, .. }
        | Instruction::DebugPrint { value, .. }
        | Instruction::ReuseLine { value, .. }
        | Instruction::Throw { value, .. }
        | Instruction::SkipDisplay { value, .. }
        | Instruction::MessageSkip { value, .. }
        | Instruction::FontStyle { value, .. }
        | Instruction::ForceKana { mode: value, .. }
        | Instruction::Assert {
            condition: value, ..
        }
        | Instruction::HtmlPrintIsland { value, .. }
        | Instruction::ReturnForm { value, .. }
        | Instruction::StringLength { value, .. }
        | Instruction::EncodeUnicode { value, .. }
        | Instruction::Randomize { seed: value, .. }
        | Instruction::ResetStain {
            character: value, ..
        }
        | Instruction::ClearLine { lines: value, .. }
        | Instruction::Redraw { mode: value, .. }
        | Instruction::PrimitiveInput { timeout: value, .. }
        | Instruction::CallTrain { count: value, .. }
        | Instruction::DoTrain { command: value, .. } => expression(value, visitor),
        Instruction::PrintValues { values, .. }
        | Instruction::PrintSingle { values, .. }
        | Instruction::Input {
            arguments: values, ..
        }
        | Instruction::TimedInput {
            arguments: values, ..
        }
        | Instruction::SetColor {
            components: values, ..
        }
        | Instruction::AddCharacters { values, .. }
        | Instruction::CharacterOperation { values, .. } => expressions(values, visitor),
        Instruction::PrintData(value) => {
            if let Some(target_value) = &value.target {
                target(target_value, visitor);
            }
            for choice in &value.choices {
                expressions(choice, visitor);
            }
        }
        Instruction::StringData(value) => {
            target(&value.target, visitor);
            for choice in &value.choices {
                expressions(choice, visitor);
            }
        }
        Instruction::PrintButton(value) => {
            expression(&value.label, visitor);
            expression(&value.value, visitor);
        }
        Instruction::HtmlPrint(value) => {
            expression(&value.value, visitor);
            optional(&value.to_buffer, visitor);
        }
        Instruction::PrintImage(value) => expressions(&value.values, visitor),
        Instruction::PrintShape { values, .. } => {
            for value in values {
                expression(&value.value, visitor);
            }
        }
        Instruction::PrintStatus { character, .. } => optional_targets(character, visitor),
        Instruction::SetFont { value, .. } => optional_targets(value, visitor),
        Instruction::Set(value) => {
            target(&value.target, visitor);
            expression(&value.value, visitor);
        }
        Instruction::SetInternal { value, .. } => expression(value, visitor),
        Instruction::ValidateCase { values, .. } => expressions(values, visitor),
        Instruction::SetMany(value) => {
            target(&value.target, visitor);
            expressions(&value.values, visitor);
        }
        Instruction::DataTableColumnOptions(value) => {
            expression(&value.table, visitor);
            expression(&value.column, visitor);
            expressions(&value.defaults, visitor);
        }
        Instruction::Add(value) => {
            target(&value.target, visitor);
            expression(&value.value, visitor);
        }
        Instruction::Update(value) => {
            target(&value.target, visitor);
            expression(&value.value, visitor);
        }
        Instruction::Times(value) => {
            target(&value.target, visitor);
            expression(&value.numerator, visitor);
        }
        Instruction::VarSet(value) => {
            target(&value.target, visitor);
            optional(&value.value, visitor);
            optional(&value.start, visitor);
            optional(&value.end, visitor);
        }
        Instruction::CharacterVarSet(value) => {
            expression(&value.index, visitor);
            optional(&value.value, visitor);
            optional(&value.start, visitor);
            optional(&value.end, visitor);
        }
        Instruction::DeclareDynamic { value, .. } => optional_targets(value, visitor),
        Instruction::InitializeLocal { values, .. } => expressions(values, visitor),
        Instruction::SaveData(value) => {
            expression(&value.slot, visitor);
            expression(&value.description, visitor);
        }
        Instruction::DeleteData { slot, .. } | Instruction::LoadData { slot, .. } => {
            expression(slot, visitor)
        }
        Instruction::LoadChara { name, .. } => expression(name, visitor),
        Instruction::SaveChara(value) => {
            expression(&value.name, visitor);
            expression(&value.description, visitor);
            expressions(&value.characters, visitor);
        }
        Instruction::BindReference { source, .. } => {
            if let ReferenceSource::Name(name) = source.as_ref() {
                expression(name, visitor);
            }
        }
        Instruction::BitUpdate(value) => {
            target(&value.target, visitor);
            expressions(&value.bits, visitor);
        }
        Instruction::Split(value) => {
            expression(&value.value, visitor);
            expression(&value.separator, visitor);
            target(&value.target, visitor);
            target(&value.count, visitor);
        }
        Instruction::HtmlTagSplit(value) => {
            expression(&value.value, visitor);
            target(&value.count, visitor);
        }
        Instruction::Swap(value) => {
            target(&value.left, visitor);
            target(&value.right, visitor);
        }
        Instruction::ArrayCopy(value) => {
            expression(&value.source, visitor);
            expression(&value.destination, visitor);
        }
        Instruction::ArrayRemove(value) => {
            target(&value.target, visitor);
            expression(&value.start, visitor);
            expression(&value.count, visitor);
        }
        Instruction::ArraySort(value) => {
            target(&value.target, visitor);
            optional(&value.start, visitor);
            optional(&value.count, visitor);
        }
        Instruction::ArrayShift(value) => {
            target(&value.target, visitor);
            expression(&value.shift, visitor);
            expression(&value.fill, visitor);
            optional(&value.start, visitor);
            optional(&value.count, visitor);
        }
        Instruction::DynamicGoto { name, .. } => expression(name, visitor),
        Instruction::JumpIfFalse { condition, .. } => expression(condition, visitor),
        Instruction::JumpIfLoopEnd(value) => {
            target(&value.variable, visitor);
            target(&value.end, visitor);
            target(&value.step, visitor);
        }
        Instruction::Call { arguments, .. } => {
            for argument in arguments.iter().flatten() {
                expression(argument, visitor);
            }
        }
        Instruction::DynamicCall(value) => {
            expression(&value.name, visitor);
            for argument in value.arguments.iter().flatten() {
                expression(argument, visitor);
            }
        }
        Instruction::Return { values, .. } => expressions(values, visitor),
        Instruction::Await { timeout, .. } | Instruction::DrawLine { value: timeout, .. } => {
            optional_targets(timeout, visitor)
        }
        Instruction::TimedWait(value) => {
            expression(&value.timeout, visitor);
            expression(&value.force, visitor);
        }
        Instruction::Audio(value) => {
            optional(&value.path, visitor);
            optional(&value.value, visitor);
        }
        Instruction::BackgroundImage { arguments, .. } | Instruction::Tooltip { arguments, .. } => {
            expressions(arguments, visitor)
        }
        Instruction::Graphics(value) => {
            expressions(&value.arguments, visitor);
            if let Some(matrix) = &value.matrix {
                target(matrix, visitor);
            }
        }
        Instruction::PickupCharacters(value) => expressions(&value.values, visitor),
        Instruction::SortCharacters { key, .. } => target(key, visitor),
        Instruction::ParameterUpdate { character, .. } => optional_targets(character, visitor),
        Instruction::Fault(value) => {
            for (value, _) in &value.checks {
                expression(value, visitor);
            }
        }
        Instruction::TrackBuiltin { .. }
        | Instruction::DebugClear { .. }
        | Instruction::HtmlPrintIslandClear { .. }
        | Instruction::Alignment { .. }
        | Instruction::BreakButton { .. }
        | Instruction::SetNamedColor { .. }
        | Instruction::ResetColor { .. }
        | Instruction::ResetGlobal { .. }
        | Instruction::ResetData { .. }
        | Instruction::VariableSize { .. }
        | Instruction::LoadGlobal { .. }
        | Instruction::SaveGlobal { .. }
        | Instruction::GetTime { .. }
        | Instruction::DumpRandom { .. }
        | Instruction::InitRandom { .. }
        | Instruction::Jump { .. }
        | Instruction::SelectDispatch(_)
        | Instruction::Begin { .. }
        | Instruction::DefaultTitle { .. }
        | Instruction::CallEvent { .. }
        | Instruction::InputAny { .. }
        | Instruction::Wait { .. }
        | Instruction::NoSkip { .. }
        | Instruction::Restart { .. }
        | Instruction::TextBox { .. }
        | Instruction::UpdateCheck { .. }
        | Instruction::Quit { .. }
        | Instruction::SaveGame { .. }
        | Instruction::StopCallTrain { .. }
        | Instruction::Yield { .. }
        | Instruction::Halt { .. } => {}
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioCommand {
    PlayBgm,
    PlaySound,
    StopBgm,
    StopSound,
    SetBgmVolume,
    SetSoundVolume,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextBoxCommand {
    Get,
    Set,
    Clear,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundImageCommand {
    Set,
    Remove,
    Clear,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TooltipCommand {
    Custom,
    Format,
    Image,
    SetColor,
    SetDelay,
    SetDuration,
    SetFont,
    SetFontSize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphicsCommand {
    Create,
    CreateFromFile,
    Load,
    Save,
    Created,
    Dispose,
    Clear,
    SetBrush,
    FillRectangle,
    SetPen,
    SetDashStyle,
    DrawLine,
    DrawGraphics,
    DrawGraphicsMasked,
    DrawGraphicsRotated,
    DrawSprite,
    SetFont,
    DrawText,
    GetFont,
    GetFontSize,
    GetFontStyle,
    GetTextSize,
    GetColor,
    GetWidth,
    GetHeight,
    GetBrush,
    GetPen,
    GetPenWidth,
    SetColor,
    SpriteCreate,
    SpriteDispose,
    SpriteDisposeAll,
    SpriteSetPosition,
    SpriteMove,
    SpriteAnimeCreate,
    SpriteAnimeAddFrame,
    SpriteGetColor,
    CbgClear,
    CbgClearButton,
    CbgRemoveButtonMap,
    CbgRemoveRange,
    CbgSetButtonMap,
    CbgSetButtonSprite,
    CbgSetGraphics,
    CbgSetSprite,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BitOperation {
    Set,
    Clear,
    Invert,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Function {
    pub id: FunctionId,
    pub name: String,
    #[serde(default)]
    pub source_name: String,
    pub entry: u32,
    pub end: u32,
    pub source: SourceId,
    #[serde(default)]
    pub span: Span,
    pub parameters: Arc<[FunctionParameter]>,
    pub local_variables: Vec<VariableId>,
    #[serde(default)]
    pub local_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub temporary_variables: Vec<VariableId>,
    #[serde(default)]
    pub labels: Vec<LocalLabel>,
    pub return_type: Option<ValueType>,
    pub event: bool,
    #[serde(default)]
    pub event_priority: bool,
    #[serde(default)]
    pub event_later: bool,
    pub event_single: bool,
    #[serde(default = "default_true")]
    pub callable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLabel {
    pub name: String,
    pub target: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionParameter {
    pub target: VariableTarget,
    pub default: Option<ExprCode>,
}

fn write_metadata_array_len(
    bytes: &mut Vec<u8>,
    len: usize,
) -> Result<(), rmp_serde::encode::Error> {
    let len = u32::try_from(len)
        .map_err(|_| rmp_serde::encode::Error::InvalidDataModel("array too large"))?;
    rmp::encode::write_array_len(bytes, len)?;
    Ok(())
}

fn write_metadata_key(bytes: &mut Vec<u8>, name: &str) -> Result<(), rmp_serde::encode::Error> {
    let mut name = name.split('_');
    let mut camel = name.next().unwrap_or_default().to_owned();
    for word in name {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            camel.push(first.to_ascii_uppercase());
            camel.extend(chars);
        }
    }
    rmp_serde::encode::write_named(bytes, &camel)
}

struct CompactFunction<'a>(&'a Function);
struct CompactLayout<'a>(&'a VariableLayout);

macro_rules! compact_record {
    ($name:ident, $record:ident, $($field:ident),+ $(,)?) => {
        impl Serialize for $name<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeTuple;
                let $record { $( $field, )+ } = self.0;
                let mut tuple = serializer.serialize_tuple([$(stringify!($field)),+].len())?;
                $( tuple.serialize_element($field)?; )+
                tuple.end()
            }
        }
    };
}

compact_record!(
    CompactLayout,
    VariableLayout,
    value_type,
    dimensions,
    character,
    constant,
    global,
    reference,
    save_data,
    dynamic,
    computed,
    forbidden,
    default_int,
    initial_values,
    initializer_span
);
compact_record!(
    CompactFunction,
    Function,
    id,
    name,
    source_name,
    entry,
    end,
    source,
    span,
    parameters,
    local_variables,
    local_names,
    temporary_variables,
    labels,
    return_type,
    event,
    event_priority,
    event_later,
    event_single,
    callable
);

macro_rules! metadata_item {
    ($bytes:expr, functions, $item:expr) => {
        rmp_serde::encode::write_named($bytes, &CompactFunction($item))?
    };
    ($bytes:expr, variable_layouts, $item:expr) => {
        rmp_serde::encode::write_named($bytes, &CompactLayout($item))?
    };
    ($bytes:expr, $name:ident, $item:expr) => {
        rmp_serde::encode::write_named($bytes, $item)?
    };
}

macro_rules! metadata_small {
    ($bytes:ident, $target:ident, $index:ident, $slots:ident, $body:block) => {{
        if $slots == 8 {
            $index += 1;
            $slots = 0;
        }
        if $target == $index $body
        $slots += 1;
    }};
}

macro_rules! metadata_field {
    ($program:ident, $bytes:ident, $target:ident, $index:ident, $slots:ident, $field:ident, single) => {{
        metadata_small!($bytes, $target, $index, $slots, {
            write_metadata_key(&mut $bytes, stringify!($field))?;
            rmp_serde::encode::write_named(&mut $bytes, &$program.$field)?;
        });
    }};
    ($program:ident, $bytes:ident, $target:ident, $index:ident, $slots:ident, $field:ident, empty) => {{
        metadata_small!($bytes, $target, $index, $slots, {
            write_metadata_key(&mut $bytes, stringify!($field))?;
            rmp::encode::write_array_len(&mut $bytes, 0)?;
        });
    }};
    ($program:ident, $bytes:ident, $target:ident, $index:ident, $slots:ident, $field:ident, chunk($size:literal)) => {{
        let values = &$program.$field;
        if values.len() <= 128 {
            metadata_small!($bytes, $target, $index, $slots, {
                write_metadata_key(&mut $bytes, stringify!($field))?;
                write_metadata_array_len(&mut $bytes, values.len())?;
                for item in values {
                    metadata_item!(&mut $bytes, $field, item);
                }
            });
        } else {
            if $slots > 0 {
                $index += 1;
                $slots = 0;
            }
            let count = values.len().div_ceil($size);
            if $target >= $index && $target - $index < count {
                let part = $target - $index;
                if part == 0 {
                    write_metadata_key(&mut $bytes, stringify!($field))?;
                    write_metadata_array_len(&mut $bytes, values.len())?;
                }
                let start = part * $size;
                let end = start.saturating_add($size).min(values.len());
                for item in &values[start..end] {
                    metadata_item!(&mut $bytes, $field, item);
                }
            }
            $index += count;
        }
    }};
}

macro_rules! program {
    ( $( $(#[$before_attr:meta])* @$before_mode:ident $(($before_size:literal))? $before:ident: $before_ty:ty, )*
      code: InstructionStore,
      $( $(#[$after_attr:meta])* @$after_mode:ident $(($after_size:literal))? $after:ident: $after_ty:ty, )* ) => {
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct Program {
            $( $(#[$before_attr])* pub $before: $before_ty, )*
            pub code: InstructionStore,
            $( $(#[$after_attr])* pub $after: $after_ty, )*
        }

        impl Program {
            pub fn cache_metadata_parts(&self) -> usize {
                self.encode_cache_metadata(usize::MAX).expect("counting metadata cannot fail").0
            }

            pub fn encode_cache_metadata_part(&self, part: usize) -> Result<Option<Vec<u8>>, rmp_serde::encode::Error> {
                let (count, bytes) = self.encode_cache_metadata(part)?;
                Ok((part < count).then_some(bytes))
            }

            fn encode_cache_metadata(&self, target: usize) -> Result<(usize, Vec<u8>), rmp_serde::encode::Error> {
                let mut bytes = Vec::new();
                if target == 0 {
                    let count = 1 $( + { let _ = stringify!($before); 1 } )*
                      $( + { let _ = stringify!($after); 1 } )*;
                    rmp::encode::write_map_len(&mut bytes, count)?;
                }
                let mut index = 0;
                let mut slots = 0;
                $( metadata_field!(self, bytes, target, index, slots, $before, $before_mode $(($before_size))?); )*
                metadata_field!(self, bytes, target, index, slots, code, empty);
                $( metadata_field!(self, bytes, target, index, slots, $after, $after_mode $(($after_size))?); )*
                Ok((index + usize::from(slots > 0), bytes))
            }

        }
    };
}

program! {
    #[serde(default)]
    @single
    translations: crate::TranslationTables,
    @single
    program_id: u64,
    @single
    profile: CompatibilityProfile,
    #[serde(default)]
    @single
    debug_mode: bool,
    #[serde(default)]
    @single
    gamebase_version_defined: bool,
    @single
    project_config: ProjectConfig,
    @chunk(1024)
    sources: Vec<String>,
    #[serde(default)]
    @chunk(1024)
    source_layers: Vec<i32>,
    #[serde(default)]
    @chunk(1024)
    source_order: Vec<u32>,
    #[serde(default)]
    @single
    hotkey: Option<crate::HotkeyProgram>,
    #[serde(default)]
    @chunk(1024)
    macro_names: Vec<String>,
    #[serde(default)]
    @chunk(1024)
    public_variable_names: Vec<String>,
    @chunk(1024)
    functions: Vec<Function>,
    @chunk(8192)
    dispatch_chains: Vec<Vec<FunctionId>>,
    @chunk(8192)
    variables: Vec<String>,
    @chunk(2048)
    variable_layouts: Vec<VariableLayout>,
    @chunk(1024)
    initial_variables: Vec<LinkedInitialVariable>,
    @chunk(1024)
    character_templates: Vec<LinkedCharacterTemplate>,
    @chunk(1024)
    index_names: Vec<LinkedIndexName>,
    @single
    index_name_provenance: IndexNameProvenance,
    #[serde(default)]
    @single
    extended_data: ExtendedDataConfig,
    @chunk(4096)
    strings: Vec<String>,
    code: InstructionStore,
    @single
    entry: Option<FunctionId>,
    #[serde(default)]
    @chunk(1024)
    builtin_usage: Vec<u32>,
    #[serde(default)]
    @chunk(32768)
    builtin_sites: Vec<(u32, u32)>,
    #[serde(default)]
    @chunk(1024)
    compile_approximations: Vec<CompileApproximation>,
    #[serde(default)]
    @chunk(1024)
    skipped_functions: Vec<SkippedFunction>,
    #[serde(default)]
    @single
    compile_stats: CompileStats,
    @chunk(1024)
    diagnostics: Vec<crate::Diagnostic>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedIndexName {
    pub variable: VariableId,
    pub dimension: u32,
    pub name: String,
    pub index: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexNameProvenance {
    pub primary: Vec<LinkedIndexName>,
    pub erd: Vec<ErdIndexDictionary>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErdIndexDictionary {
    pub name: String,
    pub entries: Vec<ErdIndexEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErdIndexEntry {
    pub name: String,
    pub index: i64,
}

impl Program {
    pub fn function(&self, id: FunctionId) -> Option<&Function> {
        self.functions.get(id as usize)
    }

    pub fn callable_function_ids(&self) -> impl Iterator<Item = (String, FunctionId)> + '_ {
        self.functions
            .iter()
            .filter(|function| {
                function.callable
                    && self
                        .dispatch_chains
                        .get(function.id as usize)
                        .is_some_and(|chain| !chain.is_empty())
            })
            .map(|function| {
                let name = if function.source_name.is_empty() {
                    &function.name
                } else {
                    &function.source_name
                };
                (self.project_config.function_name_key(name), function.id)
            })
    }

    pub fn function_id(&self, name: &str) -> Option<FunctionId> {
        let name = self.project_config.function_name_key(name);
        self.functions
            .iter()
            .find(|function| {
                function.callable
                    && self
                        .project_config
                        .function_name_key(if function.source_name.is_empty() {
                            &function.name
                        } else {
                            &function.source_name
                        })
                        == name
                    && self
                        .dispatch_chains
                        .get(function.id as usize)
                        .is_some_and(|chain| !chain.is_empty())
            })
            .map(|function| function.id)
    }
}

#[cfg(test)]
mod instruction_store_tests {
    use super::{Function, Instruction, InstructionStore, Program, Span};
    use crate::ProjectConfigValue;

    fn instruction(index: u32) -> Instruction {
        Instruction::Return {
            values: Default::default(),
            function_value: false,
            span: Span::line(index, 1, 0),
        }
    }

    #[test]
    fn preserves_chunk_boundaries_and_ranges() {
        let mut store = InstructionStore::default();
        for index in 0..8193 {
            store.push(instruction(index));
        }
        assert_eq!(store.len(), 8193);
        assert_eq!(store[4096].span(), Span::line(4096, 1, 0));
        assert_eq!(store.iter_range(4094..4098).count(), 4);
        assert_eq!(store.iter_range(8193..8193).count(), 0);
        for value in store.iter_range_mut(4096..4097) {
            *value = instruction(99);
        }
        assert_eq!(store[4096].span(), Span::line(99, 1, 0));
        assert!(store.get(8193).is_none());
        assert!(store.get_mut(8193).is_none());
        assert_eq!(store.iter().map(Instruction::span).count(), 8193);
    }

    #[test]
    fn serde_keeps_the_flat_sequence() {
        let mut store = InstructionStore::default();
        for index in 0..4097 {
            store.push(instruction(index));
        }
        let expected = (0..4097).map(instruction).collect::<Vec<_>>();
        let encoded_store = rmp_serde::to_vec(&store).expect("store encoding");
        let encoded_vec = rmp_serde::to_vec(&expected).expect("vec encoding");
        assert_eq!(encoded_store, encoded_vec);
        let decoded: InstructionStore =
            rmp_serde::from_slice(&encoded_store).expect("store decoding");
        assert_eq!(decoded, store);
    }

    #[test]
    fn cache_instructions_preserve_public_format() {
        let mut store = InstructionStore::default();
        store.push(instruction(3));
        store.push(Instruction::Halt {
            span: Span::line(4, 1, 0),
        });
        let public = rmp_serde::to_vec_named(&store).unwrap();
        let cache = rmp_serde::to_vec(&store.cache_block(0).unwrap()).unwrap();
        let mut decoded = InstructionStore::default();
        decoded
            .read_cache_block(
                &mut rmp_serde::Deserializer::new(cache.as_slice()),
                store.len(),
            )
            .unwrap();
        assert_eq!(decoded, store);
        assert_eq!(rmp_serde::to_vec_named(&decoded).unwrap(), public);
        assert!(rmp_serde::from_slice::<InstructionStore>(&cache).is_err());
    }

    #[test]
    fn rejects_invalid_chunk_layouts() {
        assert!(
            std::panic::catch_unwind(|| {
                InstructionStore::from_chunks(vec![Vec::new()]);
            })
            .is_err()
        );
        assert!(
            std::panic::catch_unwind(|| {
                InstructionStore::from_chunks(vec![
                    vec![instruction(0); 4095],
                    vec![instruction(1)],
                ]);
            })
            .is_err()
        );
    }

    #[test]
    fn rejects_oversized_and_truncated_messagepack_sequences() {
        let mut oversized = vec![0xdd];
        oversized.extend((crate::MAX_COMPILE_INSTRUCTIONS as u32 + 1).to_be_bytes());
        let error = rmp_serde::from_slice::<InstructionStore>(&oversized).unwrap_err();
        assert!(error.to_string().contains("instruction count"));
        assert!(rmp_serde::from_slice::<InstructionStore>(&[0x91]).is_err());
    }

    #[test]
    fn function_id_uses_configured_case_rules() {
        let mut program = Program::default();
        program.functions.push(Function {
            id: 0,
            name: "MIXED".into(),
            source_name: "Mixed".into(),
            entry: 0,
            end: 0,
            source: 0,
            span: Span::default(),
            parameters: std::sync::Arc::from([]),
            local_variables: Vec::new(),
            local_names: Vec::new(),
            temporary_variables: Vec::new(),
            labels: Vec::new(),
            return_type: None,
            event: false,
            event_priority: false,
            event_later: false,
            event_single: false,
            callable: true,
        });
        program.dispatch_chains.push(vec![0]);

        assert_eq!(program.function_id("mixed"), Some(0));
        program
            .project_config
            .runtime_values
            .insert("IgnoreCase".into(), ProjectConfigValue::Int(0));
        assert_eq!(program.function_id("Mixed"), Some(0));
        assert_eq!(program.function_id("MIXED"), None);

        program
            .project_config
            .runtime_values
            .insert("IgnoreCase".into(), ProjectConfigValue::Int(1));
        program.project_config.runtime_values.insert(
            "CompatiFunctionNoignoreCase".into(),
            ProjectConfigValue::Int(1),
        );
        assert_eq!(program.function_id("Mixed"), Some(0));
        assert_eq!(program.function_id("MIXED"), None);
    }

    #[test]
    fn verifier_checks_internal_temporary_ownership() {
        let mut program = Program::default();
        program.sources.push("MAIN.ERB".into());
        program.variables = vec!["__BRERA_SELECT_0_0".into(), "OTHER".into()];
        program.variable_layouts = vec![
            super::VariableLayout {
                dynamic: true,
                ..Default::default()
            };
            2
        ];
        program.code.push(Instruction::SelectDispatch(Box::new(
            super::SelectDispatchInstruction {
                variable: 0,
                integers: Vec::new(),
                strings: Vec::new(),
                fallback: 1,
                span: Span::default(),
            },
        )));
        program.code.push(Instruction::Return {
            values: Default::default(),
            function_value: false,
            span: Span::default(),
        });
        program.functions.push(Function {
            id: 0,
            name: "MAIN".into(),
            source_name: "MAIN".into(),
            entry: 0,
            end: 2,
            source: 0,
            span: Span::default(),
            parameters: Default::default(),
            local_variables: Vec::new(),
            local_names: Vec::new(),
            temporary_variables: vec![0],
            labels: Vec::new(),
            return_type: None,
            event: false,
            event_priority: false,
            event_later: false,
            event_single: false,
            callable: true,
        });
        let invalid = |program: &Program| {
            crate::verifier::verify(program)
                .iter()
                .any(|diagnostic| diagnostic.code == "E_VERIFY_TEMPORARY")
        };
        assert!(!invalid(&program));
        program.functions[0].temporary_variables.clear();
        assert!(invalid(&program));
        program.functions[0].temporary_variables = vec![0, 1];
        assert!(invalid(&program));
        program.variables[0] = "__BRERA_SELECT_1_0".into();
        program.functions[0].temporary_variables = vec![0];
        assert!(invalid(&program));
        program.variables[0] = "END".into();
        assert!(invalid(&program));
        program.functions[0].temporary_variables.clear();
        assert!(!invalid(&program));

        program.variables[0] = "__BRERA_SELECT_0_0".into();
        program.functions[0].temporary_variables = vec![0];
        program.code[0] = Instruction::Fault(Box::new(super::FaultInstruction {
            code: "E_SOURCE_LINE".into(),
            message: "invalid selection".into(),
            checks: Vec::new(),
            span: Span::default(),
        }));
        assert!(!invalid(&program));

        program.variables = vec!["INDEX".into(), "END".into(), "STEP".into()];
        program.variable_layouts = vec![
            super::VariableLayout {
                dynamic: true,
                ..Default::default()
            };
            3
        ];
        let target = |variable| super::VariableTarget {
            variable,
            indices: Vec::new(),
        };
        program.code = InstructionStore::default();
        program
            .code
            .push(Instruction::JumpIfLoopEnd(std::sync::Arc::new(
                super::JumpIfLoopEndInstruction {
                    variable: target(0),
                    end: target(1),
                    step: target(2),
                    target: 1,
                    span: Span::default(),
                },
            )));
        program.code.push(Instruction::Return {
            values: Default::default(),
            function_value: false,
            span: Span::default(),
        });
        program.functions[0].temporary_variables.clear();
        assert!(!invalid(&program));
    }
}
