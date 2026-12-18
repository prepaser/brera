use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::Arc,
};

use crate::{
    CompatibilityProfile, ComputedVariable, ExtendedDataConfig, Function, FunctionParameter,
    HotkeyProgram, LinkedCharacterTemplate, LinkedIndexName, LinkedInitialVariable, Program,
    ProjectConfig, ValueType, VariableLayout,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramLayout {
    #[serde(default)]
    pub translations: crate::TranslationTables,
    pub profile: CompatibilityProfile,
    #[serde(default)]
    pub gamebase_version_defined: bool,
    pub sources: Vec<String>,
    pub source_layers: Vec<i32>,
    pub variables: Vec<VariableLayoutDescriptor>,
    #[serde(default)]
    pub initial_variables: Vec<LinkedInitialVariable>,
    pub functions: Vec<FunctionLayoutDescriptor>,
    pub entry: Option<u32>,
    pub dispatch_chains: Vec<Vec<u32>>,
    pub character_templates: Vec<LinkedCharacterTemplate>,
    pub index_names: Vec<LinkedIndexName>,
    pub index_name_provenance: crate::IndexNameProvenance,
    pub extended_data: ExtendedDataConfig,
    pub project_config: ProjectConfig,
    pub hotkey: Option<HotkeyProgram>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableLayoutDescriptor {
    pub name: String,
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
    pub initial_values: Vec<LayoutExpression>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum LayoutExpression {
    Plain(crate::ExprCode),
    WithStrings {
        code: serde_json::Value,
        literals: Vec<LayoutLiteral>,
    },
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum LayoutLiteral {
    Text(Arc<str>),
    Invalid(u32),
}

impl fmt::Debug for LayoutLiteral {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(value) if value.chars().take(49).count() > 48 => formatter
                .debug_struct("Text")
                .field("prefix", &value.chars().take(48).collect::<String>())
                .field("bytes", &value.len())
                .finish(),
            Self::Text(value) => formatter.debug_tuple("Text").field(value).finish(),
            Self::Invalid(id) => formatter.debug_tuple("Invalid").field(id).finish(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionLayoutDescriptor {
    pub name: String,
    #[serde(default)]
    pub source_name: String,
    pub callable: bool,
    pub parameters: Vec<ParameterLayoutDescriptor>,
    pub local_variables: Vec<u32>,
    pub return_type: Option<ValueType>,
    pub event: bool,
    #[serde(default)]
    pub event_priority: bool,
    #[serde(default)]
    pub event_later: bool,
    pub event_single: bool,
    pub source: u32,
    pub dispatch_chain: Vec<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParameterLayoutDescriptor {
    pub variable: u32,
    pub rank: u32,
    #[serde(default)]
    pub indices: Vec<LayoutExpression>,
    pub default: Option<LayoutExpression>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ProgramLayoutIssue {
    Profile {
        current: CompatibilityProfile,
        candidate: CompatibilityProfile,
    },
    SourceCount {
        current: u32,
        candidate: u32,
    },
    Source {
        index: u32,
        current: String,
        candidate: String,
    },
    VariableCount {
        current: u32,
        candidate: u32,
    },
    Variable {
        index: u32,
        current: VariableLayoutDescriptor,
        candidate: VariableLayoutDescriptor,
    },
    FunctionCount {
        current: u32,
        candidate: u32,
    },
    Function {
        index: u32,
        current: FunctionLayoutDescriptor,
        candidate: FunctionLayoutDescriptor,
    },
    State {
        component: String,
    },
}

impl ProgramLayout {
    pub fn compare(&self, candidate: &Self) -> Vec<ProgramLayoutIssue> {
        let mut issues = Vec::new();
        if self.has_invalid_literals() || candidate.has_invalid_literals() {
            issues.push(ProgramLayoutIssue::State {
                component: "invalidStringLiteral".into(),
            });
        }
        if self.profile != candidate.profile {
            issues.push(ProgramLayoutIssue::Profile {
                current: self.profile,
                candidate: candidate.profile,
            });
        }
        for (component, changed) in [
            (
                "gamebaseVersionDefined",
                self.gamebase_version_defined != candidate.gamebase_version_defined,
            ),
            (
                "initialVariables",
                self.initial_variables != candidate.initial_variables,
            ),
        ] {
            if changed {
                issues.push(ProgramLayoutIssue::State {
                    component: component.into(),
                });
            }
        }
        compare_entries(
            &self.sources,
            &candidate.sources,
            |current, candidate| ProgramLayoutIssue::SourceCount { current, candidate },
            |index, current, candidate| ProgramLayoutIssue::Source {
                index,
                current,
                candidate,
            },
            &mut issues,
        );
        if self.source_layers != candidate.source_layers {
            issues.push(ProgramLayoutIssue::State {
                component: "sourceLayers".into(),
            });
        }
        compare_entries(
            &self.variables,
            &candidate.variables,
            |current, candidate| ProgramLayoutIssue::VariableCount { current, candidate },
            |index, current, candidate| ProgramLayoutIssue::Variable {
                index,
                current,
                candidate,
            },
            &mut issues,
        );
        compare_entries(
            &self.functions,
            &candidate.functions,
            |current, candidate| ProgramLayoutIssue::FunctionCount { current, candidate },
            |index, current, candidate| ProgramLayoutIssue::Function {
                index,
                current,
                candidate,
            },
            &mut issues,
        );
        for (component, changed) in [
            ("entry", self.entry != candidate.entry),
            (
                "dispatchChains",
                self.dispatch_chains != candidate.dispatch_chains,
            ),
            (
                "characterTemplates",
                self.character_templates != candidate.character_templates,
            ),
            ("indexNames", self.index_names != candidate.index_names),
            (
                "indexNameProvenance",
                self.index_name_provenance != candidate.index_name_provenance,
            ),
            ("translations", self.translations != candidate.translations),
            (
                "extendedData",
                self.extended_data != candidate.extended_data,
            ),
            (
                "projectConfig",
                self.project_config != candidate.project_config,
            ),
            ("hotkey", self.hotkey != candidate.hotkey),
        ] {
            if changed {
                issues.push(ProgramLayoutIssue::State {
                    component: component.into(),
                });
            }
        }
        issues
    }

    pub fn is_compatible_with(&self, candidate: &Self) -> bool {
        self.compare(candidate).is_empty()
    }

    fn has_invalid_literals(&self) -> bool {
        self.variables
            .iter()
            .flat_map(|variable| &variable.initial_values)
            .chain(
                self.functions
                    .iter()
                    .flat_map(|function| &function.parameters)
                    .flat_map(|parameter| parameter.indices.iter().chain(parameter.default.iter())),
            )
            .any(|expression| match expression {
                LayoutExpression::WithStrings { literals, .. } => literals
                    .iter()
                    .any(|literal| matches!(literal, LayoutLiteral::Invalid(_))),
                LayoutExpression::Plain(_) => false,
            })
    }
}

impl From<&Program> for ProgramLayout {
    fn from(program: &Program) -> Self {
        let mut builder = LayoutBuilder::new(program);
        let variables = program
            .variables
            .iter()
            .zip(&program.variable_layouts)
            .map(|(name, layout)| builder.variable(name, layout))
            .collect();
        let functions = program
            .functions
            .iter()
            .map(|function| builder.function(function))
            .collect();
        Self {
            profile: program.profile,
            gamebase_version_defined: program.gamebase_version_defined,
            sources: program.sources.clone(),
            source_layers: program.source_layers.clone(),
            variables,
            initial_variables: readonly_initial_variables(program),
            functions,
            entry: program.entry,
            dispatch_chains: program.dispatch_chains.clone(),
            character_templates: program.character_templates.clone(),
            index_names: program.index_names.clone(),
            index_name_provenance: program.index_name_provenance.clone(),
            extended_data: program.extended_data.clone(),
            translations: program.translations.clone(),
            project_config: program.project_config.clone(),
            hotkey: program.hotkey.clone(),
        }
    }
}

fn readonly_initial_variables(program: &Program) -> Vec<LinkedInitialVariable> {
    let mut values = BTreeMap::new();
    for initial in program.initial_variables.iter().filter(|initial| {
        program
            .variable_layouts
            .get(initial.variable as usize)
            .is_some_and(|layout| layout.constant)
    }) {
        values.insert((initial.variable, initial.indices.clone()), initial.clone());
    }
    values.into_values().collect()
}

struct LayoutBuilder<'a> {
    program: &'a Program,
    by_id: HashMap<u32, (usize, Arc<str>)>,
    by_value: HashMap<&'a str, (usize, Arc<str>)>,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum LiteralKey {
    Text(usize),
    Invalid(u32),
}

impl<'a> LayoutBuilder<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            by_id: HashMap::new(),
            by_value: HashMap::new(),
        }
    }

    fn variable(&mut self, name: &str, layout: &VariableLayout) -> VariableLayoutDescriptor {
        VariableLayoutDescriptor {
            name: name.into(),
            value_type: layout.value_type,
            dimensions: layout.dimensions.clone(),
            character: layout.character,
            constant: layout.constant,
            global: layout.global,
            reference: layout.reference,
            save_data: layout.save_data,
            dynamic: layout.dynamic,
            computed: layout.computed,
            forbidden: layout.forbidden,
            default_int: layout.default_int,
            initial_values: layout
                .initial_values
                .iter()
                .map(|code| self.expression(code))
                .collect(),
        }
    }

    fn function(&mut self, function: &Function) -> FunctionLayoutDescriptor {
        FunctionLayoutDescriptor {
            name: function.name.clone(),
            source_name: if self.program.project_config.function_names_ignore_case() {
                String::new()
            } else {
                function.source_name.clone()
            },
            callable: function.callable,
            parameters: function
                .parameters
                .iter()
                .map(|parameter| self.parameter(parameter))
                .collect(),
            local_variables: function.local_variables.clone(),
            return_type: function.return_type,
            event: function.event,
            event_priority: function.event_priority,
            event_later: function.event_later,
            event_single: function.event_single,
            source: function.source,
            dispatch_chain: self
                .program
                .dispatch_chains
                .get(function.id as usize)
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn parameter(&mut self, parameter: &FunctionParameter) -> ParameterLayoutDescriptor {
        ParameterLayoutDescriptor {
            variable: parameter.target.variable,
            rank: parameter.target.indices.len() as u32,
            indices: parameter
                .target
                .indices
                .iter()
                .map(|code| self.expression(code))
                .collect(),
            default: parameter.default.as_ref().map(|code| self.expression(code)),
        }
    }

    fn literal(&mut self, id: u32) -> (LiteralKey, LayoutLiteral) {
        if let Some((key, value)) = self.by_id.get(&id) {
            return (LiteralKey::Text(*key), LayoutLiteral::Text(value.clone()));
        }
        let Some(value) = self.program.strings.get(id as usize).map(String::as_str) else {
            return (LiteralKey::Invalid(id), LayoutLiteral::Invalid(id));
        };
        let next = self.by_value.len();
        let (key, value) = self
            .by_value
            .entry(value)
            .or_insert_with(|| (next, Arc::from(value)));
        let (key, value) = (*key, value.clone());
        self.by_id.insert(id, (key, value.clone()));
        (LiteralKey::Text(key), LayoutLiteral::Text(value))
    }

    fn expression(&mut self, code: &crate::ExprCode) -> LayoutExpression {
        if code.iter().all(|op| {
            matches!(
                op,
                crate::ExprOp::Int(_)
                    | crate::ExprOp::Load(_)
                    | crate::ExprOp::Unary(_)
                    | crate::ExprOp::Binary(_)
                    | crate::ExprOp::TranslateAll { .. }
            )
        }) {
            return LayoutExpression::Plain(code.clone());
        }
        // ExprCode contains only JSON-serializable primitives, sequences, and named structs.
        let mut value = serde_json::to_value(code).expect("serialize layout expression");
        let mut ids = HashMap::new();
        let mut literals = Vec::new();
        self.resolve(&mut value, &mut ids, &mut literals);
        if literals.is_empty() {
            LayoutExpression::Plain(code.clone())
        } else {
            LayoutExpression::WithStrings {
                code: value,
                literals,
            }
        }
    }

    fn resolve(
        &mut self,
        value: &mut serde_json::Value,
        ids: &mut HashMap<LiteralKey, usize>,
        literals: &mut Vec<LayoutLiteral>,
    ) {
        let mut pending = vec![value];
        while let Some(value) = pending.pop() {
            match value {
                serde_json::Value::Array(values) => pending.extend(values.iter_mut().rev()),
                serde_json::Value::Object(fields) => {
                    if matches!(
                        fields.get("op").and_then(serde_json::Value::as_str),
                        Some("string" | "literalString" | "utf16String")
                    ) && let Some(value) = fields.get_mut("arg")
                        && let Some(id) = value.as_u64().and_then(|id| u32::try_from(id).ok())
                    {
                        let (key, literal) = self.literal(id);
                        let index = *ids.entry(key).or_insert_with(|| {
                            let index = literals.len();
                            literals.push(literal);
                            index
                        });
                        *value = serde_json::Value::from(index);
                    }
                    pending.extend(fields.values_mut().rev());
                }
                _ => {}
            }
        }
    }
}

fn compare_entries<T: Clone + Eq>(
    current: &[T],
    candidate: &[T],
    count_issue: impl FnOnce(u32, u32) -> ProgramLayoutIssue,
    entry_issue: impl Fn(u32, T, T) -> ProgramLayoutIssue,
    issues: &mut Vec<ProgramLayoutIssue>,
) {
    if current.len() != candidate.len() {
        issues.push(count_issue(current.len() as u32, candidate.len() as u32));
    }
    issues.extend(
        current
            .iter()
            .zip(candidate)
            .enumerate()
            .filter(|(_, (current, candidate))| current != candidate)
            .map(|(index, (current, candidate))| {
                entry_issue(index as u32, current.clone(), candidate.clone())
            }),
    );
}
