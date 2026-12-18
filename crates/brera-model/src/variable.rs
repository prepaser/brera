use crate::{ComputedVariable, ValueType, VariableLayout};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VariableRegistrySpec {
    pub name: &'static str,
    pub string: bool,
    pub character: bool,
    pub constant: bool,
    pub global: bool,
    pub reference: bool,
    pub save_data: bool,
    pub dynamic: bool,
    pub computed: ComputedVariable,
    pub can_forbid: bool,
    pub default_int: i64,
    pub dimensions: &'static [u32],
}

include!(concat!(env!("OUT_DIR"), "/variables.rs"));

pub fn variable(name: &str) -> Option<&'static VariableRegistrySpec> {
    let name = name.trim();
    registry_variable(name).or_else(|| registry_variable(&name.to_uppercase()))
}

pub fn variable_exact(name: &str) -> Option<&'static VariableRegistrySpec> {
    registry_variable(name.trim())
}

pub fn qualified_local_layout(name: &str) -> Option<VariableLayout> {
    let (kind, owner) = name.split_once('@')?;
    if owner.is_empty() || !matches!(kind, "LOCAL" | "LOCALS" | "ARG" | "ARGS") {
        return None;
    }
    Some(VariableLayout {
        value_type: if matches!(kind, "LOCALS" | "ARGS") {
            ValueType::String
        } else {
            ValueType::Integer
        },
        dimensions: vec![if kind == "LOCAL" { 1_000 } else { 100 }],
        ..VariableLayout::default()
    })
}

fn registry_variable(name: &str) -> Option<&'static VariableRegistrySpec> {
    VARIABLES
        .binary_search_by_key(&name, |spec| spec.name)
        .ok()
        .map(|index| &VARIABLES[index])
}

impl From<&VariableRegistrySpec> for VariableLayout {
    fn from(spec: &VariableRegistrySpec) -> Self {
        Self {
            value_type: if spec.string {
                ValueType::String
            } else {
                ValueType::Integer
            },
            dimensions: spec.dimensions.to_vec(),
            character: spec.character,
            constant: spec.constant,
            global: spec.global,
            reference: spec.reference,
            save_data: spec.save_data,
            dynamic: spec.dynamic,
            computed: spec.computed,
            forbidden: false,
            default_int: spec.default_int,
            initial_values: Vec::new(),
            initializer_span: crate::Span::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ComputedVariable;

    use super::{VARIABLES, variable};

    #[test]
    fn registry_is_sorted() {
        assert_eq!(VARIABLES.len(), 154);
        assert!(VARIABLES.windows(2).all(|pair| pair[0].name < pair[1].name));
        assert_eq!(variable("cflag").map(|item| item.character), Some(true));
        assert_eq!(
            variable("tflagname").map(|item| (item.string, item.constant, item.dimensions)),
            Some((true, true, &[1_000][..]))
        );
        assert_eq!(
            variable("gamebase_gamecode").map(|item| (item.string, item.constant)),
            Some((false, true))
        );
        assert_eq!(
            variable("rand").map(|item| item.computed),
            Some(ComputedVariable::Random)
        );
    }
}
