#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinKind {
    Command,
    Expression,
    Hybrid,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinProfile {
    EmuEe,
    Brera,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostCapability {
    Vm,
    Input,
    Filesystem,
    Console,
    Graphics,
    Audio,
    Time,
    Network,
    Async,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinImplementation {
    Supported,
    Partial,
    Unimplemented,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinSuspension {
    Never,
    Input,
    Host,
    Yield,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinConstantEvaluation {
    Never,
    Arguments,
    Context,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinSignatureStatus {
    Documented,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinValueType {
    Integer,
    String,
    Variable,
    Function,
    Keyword,
    Any,
    None,
}

impl BuiltinValueType {
    pub fn value_type(self) -> Option<crate::ValueType> {
        match self {
            Self::Integer => Some(crate::ValueType::Integer),
            Self::String => Some(crate::ValueType::String),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinParameterMode {
    Value,
    Reference,
    Name,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuiltinParameterSpec {
    pub name: &'static str,
    pub value_type: BuiltinValueType,
    pub mode: BuiltinParameterMode,
    pub optional: bool,
    pub variadic: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuiltinFormSpec {
    pub name: &'static str,
    pub kind: BuiltinKind,
    pub parameters: &'static [BuiltinParameterSpec],
    pub returns: BuiltinValueType,
    pub same_type: bool,
    pub min_arity: u16,
    pub max_arity: Option<u16>,
    pub raw_arguments: &'static str,
}

impl BuiltinFormSpec {
    pub fn is_expression(&self) -> bool {
        matches!(self.kind, BuiltinKind::Expression | BuiltinKind::Hybrid)
    }

    pub fn accepts_arity(&self, actual: usize) -> bool {
        actual >= usize::from(self.min_arity)
            && self
                .max_arity
                .is_none_or(|maximum| actual <= usize::from(maximum))
    }

    pub fn accepts_types(&self, arguments: &[Option<crate::ValueType>]) -> bool {
        let types_match = arguments.iter().enumerate().all(|(index, actual)| {
            let parameter = self.parameters.get(index).or_else(|| {
                self.parameters
                    .last()
                    .filter(|parameter| parameter.variadic)
            });
            let expected = parameter.and_then(|parameter| parameter.value_type.value_type());
            expected.is_none_or(|expected| actual.is_none_or(|actual| actual == expected))
        });
        if !types_match || !self.same_type {
            return types_match;
        }
        let mut known = arguments.iter().flatten();
        let Some(first) = known.next() else {
            return true;
        };
        known.all(|value| value == first)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuiltinSpec {
    pub id: u32,
    pub name: &'static str,
    pub profiles: &'static [BuiltinProfile],
    pub kind: BuiltinKind,
    pub capability: HostCapability,
    pub special_capability: Option<SpecialCapability>,
    pub suspension: BuiltinSuspension,
    pub constant_evaluation: BuiltinConstantEvaluation,
    pub implementation: BuiltinImplementation,
    pub replacement: Option<&'static str>,
    pub signature_status: BuiltinSignatureStatus,
    pub forms: &'static [BuiltinFormSpec],
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SpecialCapability {
    Map,
    Gfx,
    Html,
    Font,
    Sprite,
    Audio,
}

impl SpecialCapability {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Gfx => "gfx",
            Self::Html => "html",
            Self::Font => "font",
            Self::Sprite => "sprite",
            Self::Audio => "audio",
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/builtins.rs"));

pub fn builtin(name: &str) -> Option<&'static BuiltinSpec> {
    let name = name.trim();
    if name.bytes().any(|value| value.is_ascii_lowercase()) {
        BUILTIN_NAME_ORDER
            .binary_search_by(|index| compare_ascii_upper(BUILTINS[*index].name, name))
            .ok()
            .map(|index| &BUILTINS[BUILTIN_NAME_ORDER[index]])
    } else {
        registry_builtin(name)
    }
}

fn compare_ascii_upper(upper: &str, value: &str) -> std::cmp::Ordering {
    let mut upper = upper.bytes();
    let mut value = value.bytes().map(|byte| byte.to_ascii_uppercase());
    loop {
        match (upper.next(), value.next()) {
            (Some(left), Some(right)) => match left.cmp(&right) {
                std::cmp::Ordering::Equal => {}
                ordering => return ordering,
            },
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

fn registry_builtin(name: &str) -> Option<&'static BuiltinSpec> {
    BUILTIN_NAME_ORDER
        .binary_search_by_key(&name, |index| BUILTINS[*index].name)
        .ok()
        .map(|index| &BUILTINS[BUILTIN_NAME_ORDER[index]])
}

#[cfg(test)]
mod tests {
    use super::{
        BUILTINS, BuiltinImplementation, BuiltinParameterMode, BuiltinProfile, BuiltinSuspension,
        BuiltinValueType, builtin, builtin_id,
    };

    #[test]
    fn registry_has_dense_ids_and_sorted_name_lookup() {
        assert_eq!(
            BUILTINS
                .iter()
                .filter(|builtin| builtin.profiles.contains(&BuiltinProfile::EmuEe))
                .count(),
            570
        );
        for (index, spec) in BUILTINS.iter().enumerate() {
            assert_eq!(spec.id as usize, index);
            assert_eq!(builtin(spec.name).map(|entry| entry.id), Some(spec.id));
            assert_eq!(
                builtin(&spec.name.to_ascii_lowercase()).map(|entry| entry.id),
                Some(spec.id)
            );
        }
        assert_eq!(builtin("abs").map(|spec| spec.name), Some("ABS"));
        assert_eq!(builtin_id::ABS, builtin("ABS").unwrap().id);
        assert_eq!(
            builtin("asyncrelease").unwrap().id,
            builtin_id::ASYNCRELEASE
        );
        assert!(builtin_id::XML_TOSTR < BUILTINS.len() as u32);
    }

    #[test]
    fn registry_exposes_the_executable_signature() {
        let input = builtin("INPUT").expect("INPUT");
        assert_eq!(input.capability, super::HostCapability::Input);
        assert_eq!(input.suspension, BuiltinSuspension::Input);
        assert_eq!(
            input.constant_evaluation,
            super::BuiltinConstantEvaluation::Never
        );
        assert_eq!(input.implementation, BuiltinImplementation::Supported);
        assert_eq!(input.forms[0].min_arity, 0);
        assert_eq!(input.forms[0].max_arity, Some(3));
        assert_eq!(
            input.forms[0].parameters[0].value_type,
            BuiltinValueType::Integer
        );

        let varset = builtin("VARSET").expect("VARSET");
        assert_eq!(
            varset.forms[0].parameters[0].mode,
            BuiltinParameterMode::Reference
        );
        assert_eq!(varset.forms[0].max_arity, Some(4));

        let mouseskip = builtin("MOUSESKIP").expect("MOUSESKIP");
        assert_eq!(mouseskip.replacement, Some("MESSKIP"));

        assert_eq!(
            builtin("ABS").unwrap().constant_evaluation,
            super::BuiltinConstantEvaluation::Arguments
        );
        assert_eq!(
            builtin("VARSIZE").unwrap().constant_evaluation,
            super::BuiltinConstantEvaluation::Context
        );
        assert_eq!(
            builtin("POWER").unwrap().constant_evaluation,
            super::BuiltinConstantEvaluation::Arguments
        );
        assert_eq!(
            builtin("RAND").unwrap().constant_evaluation,
            super::BuiltinConstantEvaluation::Never
        );
    }

    #[test]
    fn same_type_forms_compare_all_known_arguments() {
        use crate::ValueType::{Integer, String};

        let form = builtin("ALLSAMES")
            .unwrap()
            .forms
            .iter()
            .find(|form| form.is_expression())
            .unwrap();
        assert!(!form.accepts_arity(1));
        assert!(form.accepts_arity(3));
        assert!(form.accepts_types(&[Some(Integer), None, Some(Integer)]));
        assert!(!form.accepts_types(&[Some(Integer), None, Some(String)]));
    }
}
